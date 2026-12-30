use super::{
    stage::{Kind, Place, Pointer, Stage, Tile},
    *,
};
use aulora_api::{
    calls::{Grant, Participant, PutOut, VideoCodec},
    meetings::{Asked, Waiting, WaitingKind, WaitingState},
};

pub(crate) fn id(text: &str) -> Id {
    Id::new(text).unwrap()
}

pub(crate) fn row(user: &str, generation: i64) -> Participant {
    let rights = Rights {
        speak: true,
        camera: true,
        share: true,
    };
    Participant {
        user: id(user),
        generation,
        identity: format!("{user}#{generation}"),
        guest: None,
        joined_at: 0,
        media: Media::default(),
        silenced: false,
        client: (user == "me").then(|| id("tab")),
        rights: (user == "me").then_some(rights),
        share: None,
    }
}

/// Ana and me, in channel `ch`.
pub(crate) fn call(version: i64) -> Call {
    Call {
        id: id("call"),
        channel: Some(id("ch")),
        kind: CallKind::Voice,
        status: CallStatus::Active,
        initiator: id("ana"),
        version,
        room: 1,
        started_at: 1_000,
        ringing: vec![],
        unrung: false,
        sharer: None,
        participants: vec![row("ana", 1), row("me", 7)],
        alone_deadline: None,
        alone_timeout_seconds: None,
        ended_because: None,
        transcript: None,
        put_out: None,
        codecs: vec![VideoCodec::Vp8],
        report: false,
        server_now: 1_000,
    }
}

fn channel() -> Target {
    Target::Channel {
        id: id("ch"),
        kind: CallKind::Voice,
    }
}

fn joined(call: Call) -> Option<Entry> {
    Some(Entry::Joined {
        call: Box::new(call),
        generation: 7,
        created: false,
    })
}

fn allow(line: Line, names: &[&str]) -> Effect {
    Effect::Allow {
        line,
        identities: names.iter().map(ToString::to_string).collect(),
    }
}

fn leave() -> Effect {
    Effect::Leave {
        call: id("call"),
        generation: 7,
    }
}

fn media(media: Media) -> Effect {
    Effect::SetMedia {
        call: id("call"),
        generation: 7,
        media,
    }
}

/// Says that the share with this number has begun, or that it is over.
fn share(number: u32, on: bool) -> Effect {
    Effect::Share {
        call: id("call"),
        generation: 7,
        share: id(&format!("share-{number}")),
        on,
    }
}

/// In the call since 0, over line 1.
fn seated() -> Session {
    let mut session = Session::new(id("me"), id("tab"));
    let enter = Effect::Enter {
        ask: 1,
        target: channel(),
        takeover: false,
    };
    assert_eq!(session.join(channel()), [enter]);
    assert!(session.is_joining());
    let effects = session.entered(1, joined(call(1)), 0);
    assert_eq!(effects, [Effect::Connect(1), allow(1, &["ana#1"])]);
    assert_eq!(session.connected(1, 0), []);
    assert_eq!(session.link(), Some(Link::Up));
    session
}

fn hear(session: &mut Session, call: Call, now: u64) -> Vec<Effect> {
    let change = CallChange {
        id: call.id.clone(),
        call: Some(call),
    };
    session.changed(change, now)
}

#[test]
fn joining_twice_asks_once() {
    let mut session = Session::new(id("me"), id("tab"));
    session.join(channel());
    assert_eq!(session.join(channel()), []);
    session.entered(1, joined(call(1)), 0);
    assert_eq!(session.join(channel()), []);
    assert_eq!(session.join(Target::Call(id("call"))), []);
}

#[test]
fn an_answer_that_comes_too_late_gives_its_seat_back() {
    let mut session = Session::new(id("me"), id("tab"));
    session.join(channel());
    assert_eq!(session.leave(), []);
    assert_eq!(session.entered(1, joined(call(1)), 0), [leave()]);
    assert_eq!(session.link(), None);
    // The next one isn't confused by it.
    session.join(channel());
    assert_eq!(session.entered(1, None, 0), []);
    assert!(session.is_joining());
    assert_eq!(
        session.entered(2, joined(call(1)), 0)[0],
        Effect::Connect(1)
    );
}

#[test]
fn a_seat_is_taken_from_another_device_only_after_a_question() {
    let mut session = Session::new(id("me"), id("tab"));
    session.join(channel());
    let elsewhere = Entry::Elsewhere {
        call: id("call"),
        channel: None,
    };
    assert_eq!(session.entered(1, Some(elsewhere), 0), []);
    let question = Question::Elsewhere {
        call: id("call"),
        channel: None,
    };
    assert_eq!(session.question(), Some(&question));
    let enter = Effect::Enter {
        ask: 2,
        target: channel(),
        takeover: true,
    };
    assert_eq!(session.agree(), [enter]);
    assert_eq!(session.agree(), []);

    // If the list already shows it, the server isn't asked first.
    let mut session = Session::new(id("me"), id("other"));
    hear(&mut session, call(1), 0);
    assert_eq!(session.join(channel()), []);
    assert!(session.question().is_some());
    session.dismiss();
    assert_eq!(session.agree(), []);
}

#[test]
fn another_call_is_entered_only_after_a_question_and_then_ends_this_one() {
    let mut session = seated();
    let other = Target::Call(id("other"));
    assert_eq!(session.join(other.clone()), []);
    assert_eq!(session.question(), Some(&Question::Switch));
    let enter = Effect::Enter {
        ask: 2,
        target: other,
        takeover: false,
    };
    assert_eq!(session.agree(), [enter]);
    // Refused: the present call goes on.
    assert_eq!(session.entered(2, Some(Entry::Full), 0), []);
    assert_eq!(session.notice(), Some(&Notice::Full));
    assert_eq!(session.link(), Some(Link::Up));

    session.join(Target::Call(id("other")));
    session.agree();
    let new = Call {
        id: id("other"),
        channel: None,
        ..call(1)
    };
    let effects = session.entered(3, joined(new), 0);
    assert_eq!(effects[..2], [Effect::Disconnect(1), Effect::Connect(2)]);
}

#[test]
fn only_people_of_the_newest_call_are_heard() {
    let mut session = seated();
    let mut more = call(3);
    more.participants.push(row("ben", 4));
    assert_eq!(hear(&mut session, more, 0), [allow(1, &["ana#1", "ben#4"])]);
    // Older news, and the same again, change nothing.
    assert_eq!(hear(&mut session, call(2), 0), []);
    let mut fewer = call(4);
    fewer.participants.remove(0);
    assert_eq!(hear(&mut session, fewer, 0), [allow(1, &[])]);
}

#[test]
fn nothing_more_goes_into_an_old_room_once_there_is_a_new_one() {
    let mut session = seated();
    let moved = Call { room: 2, ..call(2) };
    let effects = hear(&mut session, moved, 0);
    // Whoever was put out and is still there hears and sees nothing from now on.
    let moves = [
        Effect::Disconnect(1),
        Effect::Connect(2),
        allow(2, &["ana#1"]),
    ];
    assert_eq!(effects, moves);
    assert_eq!(session.link(), Some(Link::Lost));
    assert!(!session.is_heard());
    // LiveKit closes the old room. That is no news any more.
    assert_eq!(session.over(1, false, 0), []);
    assert_eq!(session.connected(2, 0), []);
    assert_eq!(session.link(), Some(Link::Up));
    // A third room, and a fourth while that isn't there yet.
    hear(&mut session, Call { room: 3, ..call(3) }, 0);
    let effects = hear(&mut session, Call { room: 4, ..call(4) }, 0);
    assert_eq!(effects[..2], [Effect::Disconnect(3), Effect::Connect(4)]);
}

#[test]
fn the_grant_can_be_for_a_newer_room_than_the_list_knows() {
    let mut session = seated();
    let grant = Grant {
        url: "wss://calls.test".into(),
        token: "token".into(),
        generation: 7,
        room: 2,
        expires_at: 0,
        server_now: 0,
        rights: Rights::default(),
    };
    let answer = Granted::Grant { grant };
    assert!(!session.is_behind(1, &answer));
    // The old line can still send, while it only looks for a new way to say things. So it ends
    // before anything else is asked for, just as if the list had said it.
    let moves = [
        Effect::Disconnect(1),
        Effect::Connect(2),
        allow(2, &["ana#1"]),
    ];
    assert_eq!(session.granted(1, &answer), moves);
    assert_eq!(session.link(), Some(Link::Lost));
    assert!(!session.is_heard());
    // Then the list says it, and it is no news. The new line gets the same grant.
    assert_eq!(hear(&mut session, Call { room: 2, ..call(2) }, 0), []);
    assert_eq!(session.granted(2, &answer), []);
    assert_eq!(session.granted(1, &answer), [], "that line is gone");
    // The other way round it leads to where nobody should be any more.
    hear(&mut session, Call { room: 3, ..call(3) }, 0);
    assert!(session.is_behind(3, &answer));
    assert!(!session.is_behind(2, &answer), "that line is gone already");
    assert!(!session.is_behind(3, &Granted::Gone));
}

#[test]
fn a_call_that_moves_while_somebody_comes_in_is_still_connecting() {
    let mut session = Session::new(id("me"), id("tab"));
    session.join(channel());
    session.entered(1, joined(call(1)), 0);
    let moved = Call { room: 2, ..call(2) };
    let effects = hear(&mut session, moved, 0);
    assert_eq!(effects[..2], [Effect::Disconnect(1), Effect::Connect(2)]);
    assert_eq!(session.link(), Some(Link::Connecting));
}

#[test]
fn whoever_gets_no_grant_is_out_and_learns_why() {
    for (answer, notice) in [
        (Granted::Taken, Notice::TakenOver),
        (Granted::Gone, Notice::Gone),
        (Granted::Off, Notice::Stopped),
    ] {
        let mut session = seated();
        assert_eq!(session.granted(9, &answer), [], "of another line");
        assert_eq!(session.granted(1, &answer), [Effect::Disconnect(1)]);
        assert_eq!(session.notice(), Some(&notice));
    }
    // The reason can come after it.
    let mut session = seated();
    session.granted(1, &Granted::Gone);
    let mut out = call(2);
    out.participants.pop();
    out.put_out = Some(PutOut {
        because: PutOutBecause::Removed,
        ask: vec![id("ana")],
    });
    hear(&mut session, out, 0);
    let removed = Notice::Removed {
        ask: vec![id("ana")],
    };
    assert_eq!(session.notice(), Some(&removed));
}

#[test]
fn the_server_says_why_somebody_is_out() {
    let ended = |because| Call {
        status: CallStatus::Ended,
        participants: vec![],
        ended_because: Some(because),
        alone_timeout_seconds: Some(300),
        ..call(2)
    };
    let mut meeting = call(2);
    meeting.participants.pop();
    meeting.put_out = Some(PutOut {
        because: PutOutBecause::Meeting,
        ask: vec![],
    });
    let mut taken = call(2);
    taken.participants[1] = row("me", 8);
    let mut nothing = call(2);
    nothing.participants.pop();
    for (news, notice) in [
        (ended(EndedBecause::Finished), Notice::Ended),
        (ended(EndedBecause::Unanswered), Notice::Ended),
        (ended(EndedBecause::Lost), Notice::Lost),
        (
            ended(EndedBecause::Alone),
            Notice::Alone {
                after_seconds: Some(300),
            },
        ),
        (meeting, Notice::Meeting { ask: vec![] }),
        (taken, Notice::TakenOver),
        (nothing, Notice::Gone),
    ] {
        let mut session = seated();
        assert_eq!(hear(&mut session, news, 0), [Effect::Disconnect(1)]);
        assert_eq!(session.notice(), Some(&notice));
        assert_eq!(session.link(), None);
    }
}

#[test]
fn livekit_alone_ends_nothing_and_is_tried_again() {
    let mut session = seated();
    let mut now = 1_000;
    for (line, pause) in [(1, 1_000), (2, 3_000), (3, 8_000), (4, 8_000)] {
        assert_eq!(session.over(line, false, now), []);
        assert_eq!(session.link(), Some(Link::Lost));
        assert_eq!(session.tick(now + pause - 1), []);
        now += pause;
        let again = [Effect::Connect(line + 1), allow(line + 1, &["ana#1"])];
        assert_eq!(session.tick(now), again);
        assert_eq!(session.tick(now), []);
    }
    assert_eq!(
        session.over(5, false, now),
        [Effect::Disconnect(5), leave()]
    );
    assert_eq!(session.notice(), Some(&Notice::Lost));

    // A connection that held for a while starts a new count.
    let mut session = seated();
    for round in 0..10 {
        let start = u64::from(round) * 100_000;
        session.over(round + 1, false, start + 40_000);
        assert_eq!(session.tick(start + 41_000).len(), 2, "round {round}");
        session.connected(round + 2, start + 42_000);
    }
}

#[test]
fn what_the_engine_gave_up_is_not_tried_again() {
    let mut session = seated();
    session.shaken(1);
    assert_eq!(session.link(), Some(Link::Lost));
    assert_eq!(
        session.over(1, true, 90_000),
        [Effect::Disconnect(1), leave()]
    );
    // The list still has the old seat. It was this client's own, so there is no question.
    let enter = Effect::Enter {
        ask: 2,
        target: channel(),
        takeover: false,
    };
    assert_eq!(session.join(channel()), [enter]);
    assert_eq!(session.question(), None);
}

#[test]
fn a_call_that_vanishes_from_the_list_is_over_after_a_moment() {
    let none = || Calls {
        available: true,
        calls: vec![],
    };
    let mut session = seated();
    session.listed(none(), 0);
    assert_eq!(session.tick(4_999), []);
    // The list was only older than our entry.
    let list = Calls {
        available: true,
        calls: vec![call(1)],
    };
    session.listed(list, 4_999);
    assert_eq!(session.tick(6_000), []);
    let gone = CallChange {
        id: id("call"),
        call: None,
    };
    session.changed(gone, 6_000);
    assert_eq!(session.tick(11_000), [Effect::Disconnect(1)]);
    assert_eq!(session.notice(), Some(&Notice::Gone));
}

#[test]
fn whoever_loses_access_during_a_call_no_longer_sees_who_is_in_it() {
    let none = Calls {
        available: true,
        calls: vec![],
    };
    let gone = CallChange {
        id: id("call"),
        call: None,
    };
    let lose: [fn(&mut Session, Calls, CallChange); 2] = [
        |session, none, _| drop(session.listed(none, 0)),
        |session, _, gone| drop(session.changed(gone, 0)),
    ];
    for lose in lose {
        let mut session = seated();
        lose(&mut session, none.clone(), gone.clone());
        // The news can only be older than our entry, so this waits a moment.
        assert_eq!(session.live().count(), 1);
        assert_eq!(session.tick(5_000), [Effect::Disconnect(1)]);
        assert_eq!(session.notice(), Some(&Notice::Gone));
        assert_eq!(session.live().count(), 0);
        assert!(session.find(&id("call")).is_none());
    }
}

#[test]
fn it_rings_for_a_minute_and_not_after_a_no() {
    let ringing = |version| Call {
        status: CallStatus::Ringing,
        ringing: vec![id("me")],
        participants: vec![row("ana", 1)],
        started_at: 1_000,
        server_now: 11_000,
        ..call(version)
    };
    let mut session = Session::new(id("me"), id("tab"));
    hear(&mut session, ringing(1), 500);
    assert_eq!(session.incoming(500).count(), 1);
    // Ten seconds of the minute were over when it came.
    assert_eq!(session.incoming(50_499).count(), 1);
    assert_eq!(session.incoming(50_500).count(), 0);
    assert_eq!(session.decline(&id("call")), [Effect::Decline(id("call"))]);
    hear(&mut session, ringing(2), 600);
    assert_eq!(session.incoming(600).count(), 0);
    // Whoever changed their mind can still join, and somebody else's ring is
    // none of ours.
    assert_eq!(session.join(Target::Call(id("call"))).len(), 1);
    let mut other = ringing(3);
    other.ringing = vec![id("ben")];
    let mut session = Session::new(id("me"), id("tab"));
    hear(&mut session, other, 0);
    assert_eq!(session.incoming(0).count(), 0);
}

#[test]
fn answering_stops_the_ringing_at_once() {
    let mut session = Session::new(id("me"), id("tab"));
    let ringing = Call {
        status: CallStatus::Ringing,
        ringing: vec![id("me")],
        participants: vec![row("ana", 1)],
        ..call(1)
    };
    hear(&mut session, ringing, 0);
    session.join(Target::Call(id("call")));
    assert_eq!(session.incoming(0).count(), 0);
}

#[test]
fn no_sound_leaves_before_the_notice_of_a_transcript_was_seen() {
    let recorded = |version| Call {
        transcript: Some(id("t")),
        ..call(version)
    };
    let mut session = Session::new(id("me"), id("tab"));
    session.join(channel());
    let effects = session.entered(1, joined(recorded(1)), 1_000);
    assert_eq!(effects.last(), Some(&Effect::Hold(true)));
    session.connected(1, 1_500);
    // It isn't drawn yet, or the page is behind another one.
    assert_eq!(session.tick(60_000), []);
    assert_eq!(session.sees(false, 60_000), []);
    assert!(session.is_quiet());
    assert_eq!(session.sees(true, 61_000), []);
    // Looking away starts it anew.
    assert_eq!(session.sees(false, 63_999), []);
    assert_eq!(session.sees(true, 64_000), []);
    assert_eq!(session.sees(true, 66_999), []);
    assert_eq!(session.sees(true, 67_000), [Effect::Hold(false)]);
    assert!(!session.is_quiet());
    assert_eq!(
        hear(&mut session, recorded(2), 70_000),
        [],
        "the same transcript"
    );
}

#[test]
fn a_call_goes_on_when_a_transcript_starts_in_the_middle() {
    let recorded = |version, transcript| Call {
        transcript: Some(id(transcript)),
        ..call(version)
    };
    let mut session = seated();
    assert_eq!(hear(&mut session, recorded(2, "t"), 1_000), []);
    assert!(!session.is_quiet());
    // Also after the connection broke: they were heard before.
    session.over(1, false, 2_000);
    assert_eq!(hear(&mut session, recorded(3, "u"), 2_000), []);
    assert!(!session.is_quiet());
}

#[test]
fn another_transcript_before_the_first_word_waits_from_the_start() {
    let recorded = |version, transcript| Call {
        transcript: Some(id(transcript)),
        ..call(version)
    };
    let mut session = Session::new(id("me"), id("tab"));
    session.join(channel());
    session.entered(1, joined(recorded(1, "t")), 0);
    session.connected(1, 500);
    session.sees(true, 0);
    assert_eq!(hear(&mut session, recorded(2, "u"), 2_000), []);
    assert_eq!(session.sees(true, 2_000), []);
    assert_eq!(session.sees(true, 3_000), []);
    assert_eq!(session.sees(true, 5_000), [Effect::Hold(false)]);
    // Without any transcript there is nothing to wait for.
    let mut session = Session::new(id("me"), id("tab"));
    session.join(channel());
    session.entered(1, joined(recorded(1, "t")), 0);
    assert_eq!(hear(&mut session, call(2), 1_000), [Effect::Hold(false)]);
}

#[test]
fn whoever_was_silenced_stays_muted_and_unmutes_themselves_later() {
    let mut session = seated();
    let mut silenced = call(2);
    silenced.participants[1].silenced = true;
    let muted = Media {
        muted: true,
        ..Media::default()
    };
    assert_eq!(hear(&mut session, silenced, 0), [media(muted)]);
    assert!(session.is_silenced());
    assert_eq!(session.set_media(Media::default()), []);
    // Given back, and still muted until they say so.
    assert_eq!(hear(&mut session, call(3), 0), []);
    assert!(session.is_quiet());
    assert_eq!(
        session.set_media(Media::default()),
        [media(Media::default())]
    );
}

#[test]
fn a_share_ends_when_somebody_else_shares_and_not_before_the_server_knew_ours() {
    let mut session = seated();
    let shared = |version, by: Option<&str>, own: Option<&str>| {
        let mut call = call(version);
        call.sharer = by.map(id);
        call.participants[1].share = own.map(id);
        call
    };
    hear(&mut session, shared(2, Some("ana"), None), 0);
    assert_eq!(session.share(true), [share(1, true)]);
    assert_eq!(session.share(true), []);
    // From before the server knew of ours.
    assert_eq!(hear(&mut session, shared(3, Some("ana"), None), 0), []);
    // Whoever mutes says nothing about the share.
    let quiet = Media {
        muted: true,
        sharing: true,
        ..Media::default()
    };
    assert_eq!(session.set_media(quiet), [media(quiet)]);
    // Ana was faster than any news of ours. No state ever showed it.
    let late = shared(4, Some("ana"), Some("share-1"));
    assert_eq!(hear(&mut session, late, 0), [Effect::StopShare]);
    assert!(!session.media().sharing);

    // The next one is another share, and a late state of the first doesn't end it.
    assert_eq!(session.share(true), [share(2, true)]);
    let first = shared(5, Some("ana"), Some("share-1"));
    assert_eq!(hear(&mut session, first, 0), []);
    let own = shared(6, Some("me"), Some("share-2"));
    assert_eq!(hear(&mut session, own, 0), []);
    // Ana has shared and stopped in between.
    let over = shared(7, None, Some("share-2"));
    assert_eq!(hear(&mut session, over, 0), [Effect::StopShare]);
    // One that its owner ends is said, and what comes of that ends nothing.
    session.share(true);
    let shares = Some(ShareState::Shares);
    assert_eq!(session.share_told(&id("share-3"), true, shares, 0), []);
    assert_eq!(session.share(false), [share(3, false)]);
    let own = shared(8, None, Some("share-3"));
    assert_eq!(hear(&mut session, own, 0), []);
}

#[test]
fn a_share_that_the_server_does_not_take_ends_at_once() {
    for state in [
        Some(ShareState::Over),
        Some(ShareState::Taken),
        Some(ShareState::Gone),
        None,
    ] {
        let mut session = seated();
        session.share(true);
        let over = session.share_told(&id("share-1"), true, state, 0);
        assert!(!session.media().sharing);
        // The server may have it if nobody knows what it said.
        let wanted = match state {
            None => vec![Effect::StopShare, share(1, false)],
            Some(_) => vec![Effect::StopShare],
        };
        assert_eq!(over, wanted, "{state:?}");
        let ended = session.share_told(&id("share-1"), false, Some(ShareState::Over), 0);
        assert_eq!(ended, []);
        // A late answer about it says nothing about the next one.
        assert_eq!(session.share(true), [share(2, true)]);
        assert_eq!(session.share_told(&id("share-1"), true, state, 0), []);
        assert!(session.media().sharing);
    }
}

/// The server is busy, so the start is sent again after a while. Its end may not come first.
#[test]
fn the_end_of_a_share_waits_for_the_answer_to_its_start() {
    let mut session = seated();
    assert_eq!(session.share(true), [share(1, true)]);
    assert_eq!(session.share(false), []);
    assert!(!session.media().sharing);
    // Whoever shares once more and ends that too says nothing about it: nobody has heard of it.
    assert_eq!(session.share(true), []);
    assert_eq!(session.share(false), []);
    let shares = Some(ShareState::Shares);
    let end = session.share_told(&id("share-1"), true, shares, 0);
    assert_eq!(end, [share(1, false)]);
    // The next one waits for that, too.
    assert_eq!(session.share(true), []);
    let over = Some(ShareState::Over);
    let next = session.share_told(&id("share-1"), false, over, 0);
    assert_eq!(next, [share(3, true)]);
    assert_eq!(session.share_told(&id("share-3"), true, shares, 0), []);
    assert!(session.media().sharing);

    // The list of calls can say first that the start is done.
    let mut session = seated();
    session.share(true);
    session.share(false);
    let mut known = call(2);
    known.sharer = Some(id("me"));
    known.participants[1].share = Some(id("share-1"));
    assert_eq!(hear(&mut session, known, 0), [share(1, false)]);
    assert_eq!(session.share_told(&id("share-1"), true, shares, 0), []);
}

#[test]
fn an_end_without_an_answer_is_said_again_and_not_for_ever() {
    let begun = || {
        let mut session = seated();
        session.share(true);
        session.share_told(&id("share-1"), true, Some(ShareState::Shares), 0);
        assert_eq!(session.share(false), [share(1, false)]);
        session
    };
    let mut session = begun();
    let mut now = 0;
    for pause in PAUSES_MS {
        assert_eq!(session.share_told(&id("share-1"), false, None, now), []);
        assert!(!session.is_end_unheard());
        assert_eq!(session.tick(now + pause - 1), []);
        now += pause;
        assert_eq!(session.tick(now), [share(1, false)]);
        assert_eq!(session.tick(now), []);
    }
    // The person hears of it once, after the last one.
    assert_eq!(session.share_told(&id("share-1"), false, None, now), []);
    assert!(session.is_end_unheard());
    assert_eq!(session.tick(now + 60_000), []);
    session.share(true);
    assert!(!session.is_end_unheard());
    // One that begins meanwhile takes its place, and there is nothing left to end.
    let mut session = begun();
    session.share_told(&id("share-1"), false, None, 0);
    assert_eq!(session.share(true), [share(2, true)]);
    assert_eq!(session.tick(60_000), []);
    // Nor is there once the server says that nobody shares.
    let mut session = begun();
    session.share_told(&id("share-1"), false, None, 0);
    let mut nobody = call(2);
    nobody.participants[1].share = Some(id("share-1"));
    assert_eq!(hear(&mut session, nobody, 0), []);
    assert_eq!(session.tick(60_000), []);
}

#[test]
fn a_right_to_speak_that_comes_back_opens_no_microphone() {
    let listens = |version| {
        let mut call = call(version);
        call.participants[1].rights = Some(Rights {
            speak: false,
            camera: true,
            share: true,
        });
        call
    };
    let quiet = Media {
        muted: true,
        ..Media::default()
    };
    // They come in without it, and never chose to be muted.
    let mut session = Session::new(id("me"), id("tab"));
    session.join(channel());
    let effects = session.entered(1, joined(listens(1)), 0);
    let said = effects.iter().filter(|effect| **effect == media(quiet));
    assert_eq!(said.count(), 1);
    session.connected(1, 0);
    // Nor can they unmute, and what they may do doesn't try to.
    assert_eq!(session.set_media(Media::default()), []);
    assert_eq!(session.share(true), [share(1, true)]);
    assert!(session.media().muted);
    // Somebody lets them speak. That is no reason to be heard.
    let mut may = call(2);
    may.sharer = Some(id("me"));
    may.participants[1].share = Some(id("share-1"));
    assert_eq!(hear(&mut session, may, 0), []);
    assert!(session.is_quiet() && !session.is_heard());
    let loud = Media {
        sharing: true,
        ..Media::default()
    };
    assert_eq!(session.set_media(loud), [media(loud)]);
    assert!(session.is_heard());

    // The same for somebody who loses it in the middle of a call.
    let mut session = seated();
    assert_eq!(hear(&mut session, listens(2), 0), [media(quiet)]);
    assert_eq!(hear(&mut session, call(3), 0), []);
    assert!(session.is_quiet());
}

#[test]
fn a_right_that_is_taken_away_turns_the_camera_off() {
    let mut session = seated();
    let camera = Media {
        camera: true,
        ..Media::default()
    };
    session.set_media(camera);
    let mut less = call(2);
    less.participants[1].rights = Some(Rights {
        speak: true,
        ..Rights::default()
    });
    let over = [Effect::StopCamera, media(Media::default())];
    assert_eq!(hear(&mut session, less, 0), over);
}

#[test]
fn a_new_call_begins_muted_as_the_last_one_ended_and_without_a_camera() {
    let mut session = seated();
    let all = Media {
        muted: true,
        camera: true,
        ..Media::default()
    };
    session.set_media(all);
    assert_eq!(session.leave(), [Effect::Disconnect(1), leave()]);
    session.join(channel());
    let effects = session.entered(2, joined(call(9)), 0);
    let muted = Media {
        muted: true,
        ..Media::default()
    };
    assert_eq!(effects.last(), Some(&media(muted)));
}

#[test]
fn whoever_mutes_while_joining_is_muted_in_the_call() {
    let mut session = Session::new(id("me"), id("tab"));
    session.join(channel());
    let quiet = Media {
        muted: true,
        deafened: true,
        ..Media::default()
    };
    // There is no seat to say it for yet.
    assert_eq!(session.set_media(quiet), []);
    let effects = session.entered(1, joined(call(1)), 0);
    assert_eq!(effects.first(), Some(&Effect::Connect(1)));
    assert_eq!(effects.last(), Some(&media(quiet)));
    assert!(session.is_quiet());
}

#[test]
fn reports_come_only_from_a_connection_that_works() {
    let asked = |version| Call {
        report: true,
        ..call(version)
    };
    let report = || {
        vec![Effect::Report {
            call: id("call"),
            generation: 7,
        }]
    };
    let mut session = seated();
    assert_eq!(hear(&mut session, asked(2), 0), report());
    assert_eq!(session.tick(59_999), []);
    assert_eq!(session.tick(60_000), report());
    session.shaken(1);
    assert_eq!(session.tick(120_000), []);
    assert_eq!(session.connected(1, 121_000), report());
    // LiveKit is back, and is gone once more.
    assert_eq!(hear(&mut session, call(3), 122_000), []);
    assert_eq!(hear(&mut session, asked(4), 123_000), report());
}

#[test]
fn somebody_alone_is_warned_in_time_and_can_stay() {
    let mut session = seated();
    assert_eq!(session.stay(), []);
    let alone = Call {
        alone_deadline: Some(301_000),
        server_now: 1_000,
        ..call(2)
    };
    hear(&mut session, alone, 10_000);
    assert_eq!(session.alone_left(10_000), None);
    assert_eq!(session.alone_left(250_000), Some(60_000));
    assert_eq!(session.alone_left(400_000), Some(0));
    let stay = Effect::Stay {
        call: id("call"),
        generation: 7,
    };
    assert_eq!(session.stay(), [stay]);
    hear(&mut session, call(3), 260_000);
    assert_eq!(session.alone_left(260_000), None);
}

#[test]
fn the_wait_of_somebody_alone_counts_from_the_first_moment() {
    let alone = Call {
        alone_deadline: Some(51_000),
        server_now: 1_000,
        ..call(2)
    };
    // The stream can be faster than the answer, and has said it already.
    let mut session = Session::new(id("me"), id("tab"));
    session.join(channel());
    hear(&mut session, alone.clone(), 10_000);
    session.entered(1, joined(alone.clone()), 10_500);
    assert_eq!(session.alone_left(20_000), Some(40_000));
    assert_eq!(session.stay().len(), 1);
    // Or it says it afterwards.
    let mut session = Session::new(id("me"), id("tab"));
    session.join(channel());
    session.entered(1, joined(alone), 10_000);
    assert_eq!(session.alone_left(20_000), Some(40_000));
}

#[test]
fn calls_that_are_over_are_forgotten() {
    let mut session = seated();
    let other = |n: i64| Call {
        id: id(&format!("other-{n}")),
        ..ended(2, EndedBecause::Finished)
    };
    for n in 0..100 {
        hear(&mut session, other(n), 1_000);
    }
    // Said again, it doesn't stay for longer.
    let again = Call {
        version: 3,
        ..other(1)
    };
    hear(&mut session, again, 200_000);
    session.listed(list(true, vec![call(1)]), 200_000);
    session.tick(300_999);
    assert!(session.find(&id("other-1")).is_some());
    session.tick(301_000);
    assert!((0..100).all(|n| session.find(&other(n).id).is_none()));
    assert!(session.find(&id("call")).is_some());

    // One stays for as long as its end is shown.
    hear(&mut session, ended(3, EndedBecause::Finished), 400_000);
    assert_eq!(session.left(), Some(&id("call")));
    session.tick(900_000);
    assert!(session.find(&id("call")).is_some());
    session.dismiss();
    session.tick(901_000);
    assert!(session.find(&id("call")).is_none());
}

fn list(available: bool, calls: Vec<Call>) -> Calls {
    Calls { available, calls }
}

fn ended(version: i64, because: EndedBecause) -> Call {
    Call {
        status: CallStatus::Ended,
        participants: vec![],
        ended_because: Some(because),
        ..call(version)
    }
}

/// In a call, on a server that has said that it has calls.
fn served() -> Session {
    let mut session = seated();
    session.listed(list(true, vec![call(1)]), 0);
    session
}

#[test]
fn what_a_server_without_calls_says_depends_on_who_turned_them_off() {
    let mut session = Session::new(id("me"), id("tab"));
    for on in [None, Some(true), Some(false)] {
        assert_eq!(
            session.service(on),
            Service::Unknown,
            "nothing was said yet"
        );
    }
    session.listed(list(false, vec![]), 0);
    assert_eq!(session.service(None), Service::Unknown);
    let (not_set_up, switched_off) = (Off::NotSetUp, Off::SwitchedOff);
    assert_eq!(session.service(Some(true)), Service::Off(not_set_up));
    assert_eq!(session.service(Some(false)), Service::Off(switched_off));
    // Only owners can do something about the first, and the overview says what.
    assert!(not_set_up.is_explained_to_owners());
    assert!(!switched_off.is_explained_to_owners());
    assert_ne!(not_set_up.sentence(), switched_off.sentence());
    // They come back while the app is open.
    session.listed(list(true, vec![]), 1_000);
    assert_eq!(session.service(Some(true)), Service::On);
    assert_eq!(session.service(None), Service::On);
    assert_eq!(session.join(channel()).len(), 1);
}

#[test]
fn a_call_that_the_server_stops_is_told_from_one_that_ends() {
    // One message says both.
    let mut session = served();
    let effects = session.listed(list(false, vec![]), 1_000);
    assert_eq!(effects, [Effect::Disconnect(1)]);
    assert_eq!(session.notice(), Some(&Notice::Stopped));
    assert!(session.was_stopped(&id("call")));
    // The end itself comes later, and changes nothing.
    hear(&mut session, ended(5, EndedBecause::Finished), 2_000);
    assert!(session.was_stopped(&id("call")));

    // First the end, and then that there are no calls.
    let mut session = served();
    hear(&mut session, ended(2, EndedBecause::Finished), 1_000);
    assert_eq!(session.notice(), Some(&Notice::Ended));
    session.listed(list(false, vec![]), 1_100);
    assert_eq!(session.notice(), Some(&Notice::Stopped));
    assert!(session.was_stopped(&id("call")));

    // First that there are none. The call goes on until the server puts us out.
    let mut session = served();
    assert_eq!(session.listed(list(false, vec![call(1)]), 1_000), []);
    assert_eq!(session.link(), Some(Link::Up));
    let mut out = call(2);
    out.participants.pop();
    assert_eq!(hear(&mut session, out, 20_000), [Effect::Disconnect(1)]);
    assert_eq!(session.notice(), Some(&Notice::Stopped));
}

#[test]
fn an_end_with_a_reason_of_its_own_keeps_it() {
    // Long over when the calls were turned off.
    let mut session = served();
    hear(&mut session, ended(2, EndedBecause::Finished), 1_000);
    session.listed(list(false, vec![]), 60_000);
    assert_eq!(session.notice(), Some(&Notice::Ended));
    assert!(!session.was_stopped(&id("call")));
    // Somebody was alone in it at that very moment.
    let mut session = served();
    hear(&mut session, ended(2, EndedBecause::Alone), 1_000);
    session.listed(list(false, vec![]), 1_100);
    assert!(matches!(session.notice(), Some(Notice::Alone { .. })));
    assert!(!session.was_stopped(&id("call")));
    // An old link, opened after the calls were turned off.
    let mut session = Session::new(id("me"), id("tab"));
    session.listed(list(false, vec![]), 0);
    hear(&mut session, ended(2, EndedBecause::Finished), 0);
    assert!(!session.was_stopped(&id("call")));
}

#[test]
fn nothing_rings_on_a_server_without_calls() {
    let ringing = Call {
        status: CallStatus::Ringing,
        ringing: vec![id("me")],
        participants: vec![row("ana", 1)],
        ..call(1)
    };
    let mut session = Session::new(id("me"), id("tab"));
    session.listed(list(true, vec![ringing.clone()]), 0);
    assert_eq!(session.incoming(0).count(), 1);
    session.listed(list(false, vec![ringing]), 0);
    assert_eq!(session.incoming(0).count(), 0);
}

#[test]
fn the_reason_is_said_as_it_is_now() {
    let texts = [Some(Off::NotSetUp), Some(Off::SwitchedOff), None].map(stopped);
    assert!(texts[0].contains("this server") && texts[1].contains("this workspace"));
    // They are back, so nothing may say that there are none.
    assert!(!texts[2].contains("because"));
}

#[test]
fn answers_are_read_as_the_server_writes_them() {
    let grant = Grant {
        url: "wss://calls.test".into(),
        token: "token".into(),
        generation: 7,
        room: 2,
        expires_at: 5,
        server_now: 4,
        rights: Rights::default(),
    };
    for answer in [
        Granted::Grant { grant },
        Granted::Taken,
        Granted::Gone,
        Granted::Off,
    ] {
        let written = serde_json::to_value(&answer).unwrap();
        assert_eq!(granted(&written), Some(answer));
    }
    let elsewhere = |channel| Entry::Elsewhere {
        call: id("call"),
        channel,
    };
    for answer in [
        joined(call(3)).unwrap(),
        elsewhere(Some(id("ch"))),
        elsewhere(None),
        Entry::Full,
        Entry::Ended,
        Entry::Off,
    ] {
        let written = serde_json::to_value(&answer).unwrap();
        assert_eq!(entry(&written), Some(answer));
    }
    let waiting = Waiting {
        meeting: id("meeting"),
        user: id("me"),
        kind: WaitingKind::Knock,
        state: WaitingState::Waiting,
        requested_at: 1,
        expires_at: 2,
    };
    for answer in [
        Asked::Join,
        Asked::Waiting { waiting },
        Asked::Declined { retry_at: 5 },
    ] {
        let written = serde_json::to_value(&answer).unwrap();
        assert_eq!(asked(&written), Some(answer));
    }
    // What a newer server may say, and what isn't whole.
    for text in [
        r#"{"type":"later"}"#,
        r#"{"type":"joined"}"#,
        r#"{"type":"grant"}"#,
        "{}",
        "null",
    ] {
        let odd = serde_json::from_str(text).unwrap();
        assert_eq!((entry(&odd), granted(&odd)), (None, None), "{text}");
        assert_eq!(asked(&odd), None, "{text}");
    }
}

fn tile(identity: &str, kind: Kind) -> Tile {
    Tile {
        identity: identity.into(),
        kind,
    }
}

/// The people on the stage in their order. Whoever left is in brackets.
fn places(stage: &Stage) -> Vec<String> {
    let name = |place: &Place| match (place.tile.kind, place.is_left) {
        (Kind::Share, false) => format!("{} shares", place.tile.identity),
        (_, true) => format!("({})", place.tile.identity),
        (Kind::Person, false) => place.tile.identity.clone(),
    };
    stage.places().iter().map(name).collect()
}

fn with(people: &[&str], sharer: Option<&str>) -> Call {
    Call {
        participants: people.iter().map(|user| row(user, 1)).collect(),
        sharer: sharer.map(id),
        ..call(1)
    }
}

#[test]
fn people_keep_their_order_and_a_share_goes_in_front() {
    let mut stage = Stage::default();
    stage.look(&with(&["ana", "me", "ben"], None), &id("me"));
    assert_eq!(places(&stage), ["ana#1", "me#1", "ben#1"]);
    assert_eq!(stage.front(), None);
    stage.look(&with(&["ana", "me", "ben"], Some("ben")), &id("me"));
    assert_eq!(places(&stage), ["ben#1 shares", "ana#1", "me#1", "ben#1"]);
    assert_eq!(stage.front(), Some(&tile("ben#1", Kind::Share)));
    // One's own screen isn't shown to oneself.
    stage.look(&with(&["ana", "me", "ben"], Some("me")), &id("me"));
    assert_eq!(places(&stage), ["ana#1", "me#1", "ben#1"]);
    assert_eq!(stage.front(), None);
}

#[test]
fn nothing_moves_under_the_pointer() {
    let mut stage = Stage::default();
    let me = id("me");
    stage.look(&with(&["ana", "me", "ben"], None), &me);
    stage.hold(true);
    // Ana goes, Cleo comes and shares.
    stage.look(&with(&["me", "ben", "cleo"], Some("cleo")), &me);
    assert_eq!(places(&stage), ["(ana#1)", "me#1", "ben#1"]);
    assert!(stage.is_left(&tile("ana#1", Kind::Person)));
    assert_eq!(stage.front(), None);
    assert!(stage.has_news());
    // Ana was only gone for a moment.
    stage.look(&with(&["me", "ben", "cleo", "ana"], Some("cleo")), &me);
    assert_eq!(places(&stage), ["ana#1", "me#1", "ben#1"]);
    stage.hold(false);
    let all = ["cleo#1 shares", "me#1", "ben#1", "cleo#1", "ana#1"];
    assert_eq!(places(&stage), all);
    assert_eq!(stage.front(), Some(&tile("cleo#1", Kind::Share)));
    assert!(!stage.has_news());
}

#[test]
fn only_a_pointer_that_somebody_moves_holds_the_stage() {
    let mut pointer = Pointer::default();
    // The stage is drawn under it, and Safari tells of moves that nobody made.
    assert_eq!(pointer.enters(), None);
    assert_eq!(pointer.moves((40, 50)), None);
    assert_eq!(pointer.moves((40, 50)), None);
    assert_eq!(pointer.moves((41, 50)), Some(true));
    assert_eq!(pointer.moves((42, 50)), None, "it holds already");
    assert_eq!(pointer.leaves(), Some(false));
    assert_eq!(pointer.leaves(), None);
    // From beside the stage onto it.
    assert_eq!(pointer.moves((0, 0)), None);
    assert_eq!(pointer.enters(), None);
    assert_eq!(pointer.moves((40, 50)), Some(true));
}

#[test]
fn what_somebody_put_in_front_stays_there_until_it_is_gone() {
    let mut stage = Stage::default();
    let me = id("me");
    let ben = tile("ben#1", Kind::Person);
    stage.look(&with(&["ana", "me", "ben"], None), &me);
    stage.hold(true);
    stage.pin(&ben);
    assert_eq!(stage.front(), Some(&ben), "a click works at once");
    stage.hold(false);
    // A share doesn't take the place of what was chosen.
    stage.look(&with(&["ana", "me", "ben"], Some("ana")), &me);
    assert!(stage.is_pinned(&ben));
    assert_eq!(stage.front(), Some(&ben));
    stage.pin(&ben);
    assert_eq!(stage.front(), Some(&tile("ana#1", Kind::Share)));
    stage.pin(&ben);
    stage.look(&with(&["ana", "me"], Some("ana")), &me);
    assert_eq!(stage.front(), Some(&tile("ana#1", Kind::Share)));
    // And it doesn't jump in front when it comes back.
    stage.look(&with(&["ana", "me", "ben"], Some("ana")), &me);
    assert!(!stage.is_pinned(&ben));
}

fn meeting() -> Target {
    Target::Meeting {
        meeting: id("m"),
        call: None,
    }
}

fn enter_meeting(ask: u32, takeover: bool, claim: Option<Claim>) -> Effect {
    Effect::EnterMeeting {
        ask,
        meeting: id("m"),
        takeover,
        claim,
    }
}

#[test]
fn a_meeting_is_joined_like_any_call() {
    let mut session = Session::new(id("me"), id("tab"));
    assert_eq!(session.join(meeting()), [enter_meeting(1, false, None)]);
    assert!(session.is_joining());
    let entry = joined(call(1)).unwrap();
    let effects = session.entered_meeting(1, Some(MeetingEntry::Entered { entry }), 0);
    assert_eq!(effects[0], Effect::Connect(1));
    // Its call is known by now, so another click changes nothing.
    let again = Target::Meeting {
        meeting: id("m"),
        call: Some(id("call")),
    };
    assert_eq!(session.join(again), []);
    assert_eq!(session.question(), None);
}

#[test]
fn others_are_put_out_of_a_channel_only_after_a_question() {
    let claim = Claim {
        call: id("call"),
        seen: 4,
    };
    let in_use = |claim: &Claim| {
        Some(MeetingEntry::InUse {
            claim: claim.clone(),
            count: 2,
            people: vec![id("ana")],
        })
    };
    let mut session = Session::new(id("me"), id("tab"));
    session.join(meeting());
    assert_eq!(session.entered_meeting(1, in_use(&claim), 0), []);
    let Some(Question::InUse { count: 2, .. }) = session.question() else {
        panic!("nobody was asked");
    };
    let sure = session.agree();
    assert_eq!(sure, [enter_meeting(2, false, Some(claim.clone()))]);
    // Somebody else has come since then.
    let more = Claim { seen: 5, ..claim };
    session.entered_meeting(2, in_use(&more), 0);
    session.dismiss();
    assert_eq!(session.question(), None);
    assert_eq!(session.agree(), []);
    // On another device too. What was agreed to stays agreed.
    session.join(meeting());
    let elsewhere = Entry::Elsewhere {
        call: id("other"),
        channel: None,
    };
    session.entered_meeting(3, Some(MeetingEntry::Entered { entry: elsewhere }), 0);
    assert_eq!(session.agree(), [enter_meeting(4, true, None)]);
    session.entered_meeting(4, in_use(&more), 0);
    assert_eq!(session.agree(), [enter_meeting(5, true, Some(more))]);
}

#[test]
fn a_meeting_that_cannot_be_joined_says_why() {
    for (answer, notice) in [
        (
            MeetingEntry::NotOpen { opens_at: 9 },
            Notice::NotOpen { opens_at: 9 },
        ),
        (MeetingEntry::MustAsk, Notice::MustAsk),
        (MeetingEntry::Occupied, Notice::Occupied),
        (MeetingEntry::Ended, Notice::Ended),
    ] {
        let written = serde_json::to_value(&answer).unwrap();
        assert_eq!(meeting_entry(&written), Some(answer.clone()));
        let mut session = Session::new(id("me"), id("tab"));
        session.join(meeting());
        assert_eq!(session.entered_meeting(9, Some(answer.clone()), 0), []);
        assert_eq!(session.notice(), None, "an answer to something else");
        session.entered_meeting(1, Some(answer), 0);
        assert_eq!(session.notice(), Some(&notice));
        assert!(!session.is_joining());
    }
    for answer in [
        MeetingEntry::Entered { entry: Entry::Full },
        MeetingEntry::InUse {
            claim: Claim {
                call: id("call"),
                seen: 4,
            },
            count: 1,
            people: vec![],
        },
    ] {
        let written = serde_json::to_value(&answer).unwrap();
        assert_eq!(meeting_entry(&written), Some(answer));
    }
}
