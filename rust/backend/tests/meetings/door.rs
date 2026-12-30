//! Coming early, knocking, and a door that a host has closed.
use crate::{
    hall::{Hall, event, open},
    world::{MINUTE, SECOND, code, enter, id, users},
};
use aulora_api::{
    Code, Id,
    access::Kick,
    calls::{CallStatus, GetCall, LeaveCall},
    meetings::*,
};

fn ask(meeting: &Id) -> AskToJoin {
    AskToJoin {
        meeting: meeting.clone(),
    }
}

fn admit(meeting: &Id, user: &str) -> AdmitWaiting {
    AdmitWaiting {
        meeting: meeting.clone(),
        user: id(user),
    }
}

fn decline(meeting: &Id, user: &str) -> DeclineWaiting {
    DeclineWaiting {
        meeting: meeting.clone(),
        user: id(user),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_lets_early_people_in() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let (sam, boss) = (hall.person("sam").await, hall.person("boss").await);
    let meeting = hall.plan(&mira, |_| {}).await;
    let mut host = hall.server.connect(&mira.token).await;
    open::<Meetings>(&mut host, "meetings").await;
    let mut other = hall.server.connect(&sam.token).await;
    open::<Meetings>(&mut other, "meetings").await;
    let Asked::Waiting { waiting } = hall.run(&theo, &ask(&meeting)).await.unwrap() else {
        panic!("not waiting");
    };
    assert_eq!(
        (waiting.kind, waiting.state),
        (WaitingKind::Early, WaitingState::Waiting)
    );
    let seen: WaitingChange = event(&mut host, "waiting").await;
    assert_eq!(seen.waiting.len(), 1);
    let seen: WaitingChange = event(&mut other, "waiting").await;
    assert!(seen.waiting.is_empty() && seen.own.is_none());
    // Asking again keeps the place.
    hall.server.advance(SECOND);
    let Asked::Waiting { waiting: again } = hall.run(&theo, &ask(&meeting)).await.unwrap() else {
        panic!("not waiting");
    };
    assert_eq!(again.requested_at, waiting.requested_at);
    hall.run(&sam, &ask(&meeting)).await.unwrap();

    // Whoever isn't a host answers nobody.
    assert_eq!(
        code(hall.run(&sam, &admit(&meeting, "theo")).await),
        Code::Denied
    );
    let all = AdmitEarly {
        meeting: meeting.clone(),
    };
    assert_eq!(hall.run(&mira, &all).await.unwrap(), 2);
    assert_eq!(
        code(hall.run(&mira, &admit(&meeting, "theo")).await),
        Code::Conflict
    );
    let (call, _) = hall.enter(&theo, &meeting).await;
    hall.enter(&sam, &meeting).await;
    // An administrator needs nobody, and the host themselves waits like others.
    hall.enter(&boss, &meeting).await;
    assert!(matches!(
        hall.try_join(&mira, &meeting).await.unwrap(),
        MeetingEntry::NotOpen { .. }
    ));
    assert_eq!(hall.see(&theo, &call.id).await.participants.len(), 3);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn someone_without_an_invitation_knocks() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let sam = hall.person("sam").await;
    let meeting = hall
        .plan(&mira, |plan| {
            (plan.invite_only, plan.people) = (true, vec![id("theo")])
        })
        .await;
    hall.server.advance(6 * MINUTE);
    hall.jobs().await;
    let (call, _) = hall.enter(&theo, &meeting).await;
    hall.moments().await;
    assert_eq!(
        hall.try_join(&sam, &meeting).await.unwrap(),
        MeetingEntry::MustAsk
    );
    // Nor through the channel or the call itself.
    assert_eq!(
        code(hall.run(&sam, &enter(&sam, &call.id)).await),
        Code::Denied
    );
    hall.run(&sam, &ask(&meeting)).await.unwrap();
    hall.run(&sam, &ask(&meeting)).await.unwrap();
    // The hosts hear of it once.
    assert_eq!(hall.moments().await, ["sam knocked mira"]);
    hall.run(&mira, &decline(&meeting, "sam")).await.unwrap();
    let retry_at = hall.now() + MINUTE;
    assert_eq!(
        hall.run(&sam, &ask(&meeting)).await.unwrap(),
        Asked::Declined { retry_at }
    );
    // Going away and coming back isn't a way around the wait.
    let stop = StopAsking {
        meeting: meeting.clone(),
    };
    hall.run(&sam, &stop).await.unwrap();
    assert_eq!(
        hall.run(&sam, &ask(&meeting)).await.unwrap(),
        Asked::Declined { retry_at }
    );
    hall.server.advance(MINUTE);
    assert!(matches!(
        hall.run(&sam, &ask(&meeting)).await.unwrap(),
        Asked::Waiting { .. }
    ));
    for answer in hall.twice(&mira, &admit(&meeting, "sam")).await {
        answer.unwrap();
    }
    let (_, generation) = hall.enter(&sam, &meeting).await;
    let leave = LeaveCall {
        call: call.id.clone(),
        generation,
    };
    hall.run(&sam, &leave).await.unwrap();
    // The answer holds, so that they can come back.
    assert_eq!(users(&hall.enter(&sam, &meeting).await.0), ["theo", "sam"]);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_was_let_in_can_come_back_until_the_new_end() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let sam = hall.person("sam").await;
    // It ends in 40 minutes.
    let meeting = hall
        .plan(&mira, |plan| {
            (plan.invite_only, plan.people) = (true, vec![id("theo")])
        })
        .await;
    hall.server.advance(6 * MINUTE);
    hall.jobs().await;
    hall.run(&sam, &ask(&meeting)).await.unwrap();
    hall.run(&mira, &admit(&meeting, "sam")).await.unwrap();
    let change = |minutes, people| UpdateMeeting {
        meeting: meeting.clone(),
        title: None,
        description: None,
        starts_at: None,
        duration_minutes: Some(minutes),
        lead_minutes: None,
        people,
        roles: None,
        invite_only: None,
        before_title: None,
        before_description: None,
        before_starts_at: None,
        before_duration_minutes: None,
        before_lead_minutes: None,
        before_people: None,
        before_roles: None,
    };
    hall.run(&mira, &change(90, None)).await.unwrap();
    // Longer than the first admission would have lasted.
    hall.server.advance(49 * MINUTE);
    hall.jobs().await;
    hall.enter(&sam, &meeting).await;
    // Longer again, and Theo is off the list while they are in the call.
    hall.enter(&theo, &meeting).await;
    let without = change(150, Some(vec![id("mira")]));
    hall.run(&mira, &without).await.unwrap();
    hall.server.advance(60 * MINUTE);
    hall.jobs().await;
    hall.enter(&theo, &meeting).await;
    hall.enter(&sam, &meeting).await;
    // Not for longer than that: it is over in 45 minutes.
    let until = "SELECT count(DISTINCT expires_at) FROM meeting_waiting WHERE state = 'admitted'";
    assert_eq!(hall.count(until).await, 1);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_waits_early_waits_for_the_new_opening() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let sam = hall.person("sam").await;
    let starts_at = hall.now() + 60 * MINUTE;
    let meeting = hall
        .plan(&mira, |plan| {
            (plan.starts_at, plan.lead_minutes) = (starts_at, Some(30));
        })
        .await;
    hall.run(&theo, &ask(&meeting)).await.unwrap();
    hall.run(&sam, &ask(&meeting)).await.unwrap();
    hall.run(&mira, &decline(&meeting, "sam")).await.unwrap();
    let until = async |user: &str| {
        let row = format!("SELECT expires_at FROM meeting_waiting WHERE user_id = '{user}'");
        hall.count(&row).await
    };
    let refused = until("sam").await;
    assert_eq!(until("theo").await, starts_at - 20 * MINUTE);
    // Nothing but how early it opens, in both directions.
    for (lead, wait) in [(0, 10), (45, -35)] {
        let change = UpdateMeeting {
            meeting: meeting.clone(),
            title: None,
            description: None,
            starts_at: None,
            duration_minutes: None,
            lead_minutes: Some(lead),
            people: None,
            roles: None,
            invite_only: None,
            before_title: None,
            before_description: None,
            before_starts_at: None,
            before_duration_minutes: None,
            before_lead_minutes: None,
            before_people: None,
            before_roles: None,
        };
        hall.run(&mira, &change).await.unwrap();
        assert_eq!(until("theo").await, starts_at + wait * MINUTE);
    }
    assert_eq!(until("sam").await, refused, "their answer stays as it is");
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_knock_that_nobody_answers_ends() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, sam) = (hall.person("mira").await, hall.person("sam").await);
    let meeting = hall.plan(&mira, |plan| plan.invite_only = true).await;
    hall.server.advance(6 * MINUTE);
    hall.jobs().await;
    hall.run(&sam, &ask(&meeting)).await.unwrap();
    hall.server.advance(10 * MINUTE);
    assert_eq!(
        code(hall.run(&mira, &admit(&meeting, "sam")).await),
        Code::Conflict
    );
    hall.pass(MINUTE).await;
    assert_eq!(hall.count("SELECT count(*) FROM meeting_waiting").await, 0);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_closed_door_keeps_newcomers_out_and_nobody_who_was_in() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let sam = hall.person("sam").await;
    let meeting = hall.plan(&mira, |_| {}).await;
    hall.server.advance(6 * MINUTE);
    hall.jobs().await;
    let (call, generation) = hall.enter(&theo, &meeting).await;
    let lock = |locked| LockMeeting {
        meeting: meeting.clone(),
        locked,
    };
    assert_eq!(code(hall.run(&theo, &lock(true)).await), Code::Denied);
    hall.run(&mira, &lock(true)).await.unwrap();
    assert_eq!(
        hall.try_join(&sam, &meeting).await.unwrap(),
        MeetingEntry::MustAsk
    );
    assert_eq!(
        code(hall.run(&sam, &enter(&sam, &call.id)).await),
        Code::Denied
    );
    hall.enter(&mira, &meeting).await;
    let leave = LeaveCall {
        call: call.id.clone(),
        generation,
    };
    hall.run(&theo, &leave).await.unwrap();
    hall.enter(&theo, &meeting).await;
    hall.run(&mira, &lock(false)).await.unwrap();
    hall.enter(&sam, &meeting).await;
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_room_without_a_channel_admits_only_its_own() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let sam = hall.person("sam").await;
    let meeting = hall
        .plan(&mira, |plan| {
            (plan.channel, plan.people) = (None, vec![id("theo")])
        })
        .await;
    hall.server.advance(6 * MINUTE);
    hall.jobs().await;
    let (call, generation) = hall.enter(&mira, &meeting).await;
    assert_eq!(call.channel, None);
    let old = hall.connect(&mira, &call.id, generation).await;
    let (_, generation) = hall.enter(&theo, &meeting).await;
    let token = hall.connect(&theo, &call.id, generation).await;
    assert_eq!(hall.livekit.people().len(), 2);
    // For everyone else, the call doesn't exist.
    assert_eq!(
        code(hall.run(&sam, &enter(&sam, &call.id)).await),
        Code::NotFound
    );
    let look = GetCall {
        call: call.id.clone(),
    };
    assert_eq!(code(hall.ask(&sam, &look).await), Code::NotFound);

    // Someone who loses the workspace in the middle is out at once.
    let boss = hall.person("boss").await;
    let kick = Kick { user: id("theo") };
    hall.run(&boss, &kick).await.unwrap();
    assert_eq!(users(&hall.see(&mira, &call.id).await), ["mira"]);
    hall.jobs().await;
    assert_eq!(hall.livekit.people().len(), 1);
    assert!(!hall.livekit.connect(&token));
    assert!(hall.livekit.connect(&old));
    assert_eq!(hall.see(&mira, &call.id).await.status, CallStatus::Active);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_people_who_join_at_once_meet_in_one_room() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let meeting = hall
        .plan(&mira, |plan| {
            (plan.channel, plan.people) = (None, vec![id("theo")])
        })
        .await;
    hall.server.advance(6 * MINUTE);
    let (one, two) = tokio::join!(
        hall.try_join(&mira, &meeting),
        hall.try_join(&theo, &meeting)
    );
    let (one, two) = (Hall::entered(one.unwrap()).0, Hall::entered(two.unwrap()).0);
    assert_eq!(one.id, two.id);
    assert_eq!(hall.see(&mira, &one.id).await.participants.len(), 2);
    hall.close().await;
}
