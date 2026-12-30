//! Planning, changing and cancelling, and what happens by itself.
use crate::{
    hall::{Hall, event, open},
    world::{MINUTE, Person, code, id, users, voice},
};
use aulora_api::{
    Code, Command, Id,
    access::{Permission, Permissions, RemoveChannelMember},
    calls::{
        CallChange, CallStatus, Calls, EndCall, LeaveCall, PutOutBecause, RemoveFromCall, Silence,
    },
    meetings::*,
    notes::{DeleteNote, GetNote},
};
use aulora_backend::{Ctx, Handle, Module, Result};
use serde::{Deserialize, Serialize};

const HOUR: i64 = 60 * MINUTE;

#[tokio::test(flavor = "multi_thread")]
async fn a_plan_needs_the_permission_a_place_and_a_time() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let refused = hall.run(&theo, &hall.wish(|_| {})).await;
    assert_eq!(code(refused), Code::Denied);
    type Change = fn(&mut CreateMeeting);
    let wrong: [Change; 13] = [
        |plan| plan.title = "  ".into(),
        |plan| plan.title = "a\nb".into(),
        |plan| plan.title = "é".repeat(MAX_TITLE + 1),
        |plan| plan.description = "é".repeat(MAX_DESCRIPTION + 1),
        |plan| plan.starts_at -= 12 * MINUTE,
        |plan| plan.starts_at += MAX_AHEAD_MS,
        |plan| plan.duration_minutes = Some(4),
        |plan| plan.duration_minutes = Some(MAX_DURATION + 1),
        |plan| plan.channel = None,
        |plan| plan.channel = Some(id("text")),
        |plan| (plan.channel, plan.people) = (None, vec![id("stranger")]),
        |plan| (plan.channel, plan.roles) = (None, vec![id("gone")]),
        |plan| {
            plan.invite_only = true;
            plan.people = (0..=MAX_PEOPLE).map(|n| id(&format!("p{n}"))).collect();
        },
    ];
    for (at, change) in wrong.into_iter().enumerate() {
        let refused = hall.run(&mira, &hall.wish(change)).await;
        assert_eq!(code(refused), Code::Invalid, "{at}");
    }
    // A channel that the planner can't see doesn't exist.
    hall.sql("DELETE FROM channel_members WHERE channel_id = 'den' AND user_id = 'mira'")
        .await;
    let hidden = hall.wish(|plan| plan.channel = Some(id("den")));
    assert_eq!(code(hall.run(&mira, &hidden).await), Code::NotFound);

    // Just now is fine, because filling in a form takes time.
    let now = hall
        .plan(&mira, |plan| plan.starts_at -= 10 * MINUTE + 30_000)
        .await;
    let meeting = hall.ask(&theo, &GetMeeting { meeting: now }).await.unwrap();
    assert!(meeting.invited && !meeting.hosts && !meeting.early);
    hall.addon("scheduledCalls", false).await;
    assert_eq!(
        code(hall.run(&mira, &hall.wish(|_| {})).await),
        Code::Denied
    );
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plan_that_is_sent_twice_is_one_meeting() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let mira = hall.person("mira").await;
    let plan = hall.wish(|plan| (plan.invite_only, plan.people) = (true, vec![id("theo")]));
    let made = hall.twice(&mira, &plan).await;
    let ids: Vec<_> = made.into_iter().map(Result::unwrap).collect();
    assert_eq!(ids[0], ids[1]);
    assert_eq!(hall.count("SELECT count(*) FROM meetings").await, 1);
    assert_eq!(hall.moments().await, ["planned theo"]);
    let titles = hall
        .text("SELECT title || coalesce(description, '') FROM meetings")
        .await;
    assert!(!titles.unwrap().contains("Plan"));
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_meeting_has_one_note_that_is_found_again() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let sam = hall.person("sam").await;
    let wish = |plan: &mut CreateMeeting| {
        (plan.invite_only, plan.people) = (true, vec![id("theo"), id("sam")]);
        plan.channel = None;
    };
    let meeting = hall.plan(&mira, wish).await;
    let note = NoteOfMeeting {
        meeting: meeting.clone(),
    };
    let get = GetMeeting {
        meeting: meeting.clone(),
    };
    let bits = |list: &[Permission]| Permissions::of(list).bits();
    let see = bits(&[Permission::ViewNotes]);
    let make = bits(&[
        Permission::ViewNotes,
        Permission::CreateNotes,
        Permission::DeleteNotes,
    ]);
    hall.sql(&format!(
        "INSERT INTO roles (id, name, position, permissions) VALUES
            ('seers', 'seers', 5, {see}), ('makers', 'makers', 6, {make});
         INSERT INTO member_roles VALUES ('mira', 'makers'), ('theo', 'seers');"
    ))
    .await;
    // The addon is off, or the right is missing.
    assert_eq!(code(hall.run(&mira, &note).await), Code::Denied);
    hall.addon("notes", true).await;
    for person in [&theo, &sam] {
        assert_eq!(code(hall.run(person, &note).await), Code::Denied);
    }
    assert_eq!(hall.count("SELECT count(*) FROM notes").await, 0);

    let made = hall.twice(&mira, &note).await;
    let made: Vec<_> = made.into_iter().map(Result::unwrap).collect();
    assert_eq!(made[0], made[1]);
    let first = hall.run(&mira, &note).await.unwrap();
    // Theo may only read notes, and that is enough for one that is there.
    assert_eq!(hall.run(&theo, &note).await.unwrap(), first);
    assert_eq!(hall.count("SELECT count(*) FROM notes").await, 1);
    let found = hall.ask(&theo, &get).await.unwrap();
    assert_eq!(found.note, Some(first.clone()));
    let read = GetNote {
        note: first.clone(),
    };
    let read = hall.ask(&theo, &read).await.unwrap();
    assert_eq!(read.summary.title, "Plan");
    // Sam sees the meeting and no notes.
    assert_eq!(hall.ask(&sam, &get).await.unwrap().note, None);
    assert_eq!(code(hall.run(&sam, &note).await), Code::Denied);

    // Without the note there can be another one.
    let mut socket = hall.server.connect(&theo.token).await;
    open::<Meetings>(&mut socket, "meetings").await;
    let gone = DeleteNote {
        note: first.clone(),
        revision: None,
    };
    hall.run(&mira, &gone).await.unwrap();
    let change: MeetingChange = event(&mut socket, "meeting").await;
    assert_eq!(change.meeting.unwrap().note, None);
    assert_ne!(hall.run(&mira, &note).await.unwrap(), first);

    // Whoever can't see the meeting learns nothing.
    let hidden = NoteOfMeeting {
        meeting: hall
            .plan(&mira, |plan| {
                (plan.channel, plan.people) = (None, vec![id("sam")])
            })
            .await,
    };
    hall.run(&mira, &hidden).await.unwrap();
    assert_eq!(code(hall.run(&theo, &hidden).await), Code::NotFound);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_plans_at_once_cannot_pass_the_limit() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let mira = hall.person("mira").await;
    hall.plan(&mira, |_| {}).await;
    hall.sql(
        "INSERT INTO meetings (id, title, starts_at, lead_minutes, channel_id, invite_only,
            created_by, status, created_at, updated_at)
         SELECT 'm' || n, title, starts_at, 5, 'voice', false, 'mira', 'scheduled', 1, 1
         FROM meetings, generate_series(1, 48) n",
    )
    .await;
    let plan = hall.wish(|_| {});
    let both = tokio::join!(hall.run(&mira, &plan), hall.run(&mira, &plan));
    let codes = [both.0.map_err(|e| e.code()), both.1.map_err(|e| e.code())];
    assert_eq!(codes.iter().filter(|made| made.is_ok()).count(), 1);
    assert!(codes.contains(&Err(Code::Conflict)));
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_sees_a_meeting_that_does_not_concern_them() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let (sam, owner) = (hall.person("sam").await, hall.person("owner").await);
    let den = hall
        .plan(&mira, |plan| plan.channel = Some(id("den")))
        .await;
    let own = |plan: &mut CreateMeeting| (plan.channel, plan.people) = (None, vec![id("theo")]);
    let room = hall.plan(&mira, own).await;
    let all = ListMeetings {
        from: None,
        until: None,
        after: None,
        limit: None,
    };
    assert_eq!(hall.ask(&theo, &all).await.unwrap().len(), 2);
    assert_eq!(
        hall.ask(&owner, &all).await.unwrap().len(),
        1,
        "not the den"
    );
    assert!(hall.ask(&sam, &all).await.unwrap().is_empty());
    for meeting in [&den, &room] {
        let meeting = meeting.clone();
        let hidden = GetMeeting {
            meeting: meeting.clone(),
        };
        assert_eq!(code(hall.ask(&sam, &hidden).await), Code::NotFound);
        assert_eq!(code(hall.try_join(&sam, &meeting).await), Code::NotFound);
        let ask = AskToJoin {
            meeting: meeting.clone(),
        };
        assert_eq!(code(hall.run(&sam, &ask).await), Code::NotFound);
        let cancel = CancelMeeting {
            meeting: meeting.clone(),
        };
        assert_eq!(code(hall.run(&sam, &cancel).await), Code::NotFound);
    }
    let mut socket = hall.server.connect(&sam.token).await;
    let seen: Meetings = open(&mut socket, "meetings").await;
    assert!(seen.meetings.is_empty() && seen.waiting.is_empty());

    // Whoever holds an invited role is invited, also through everyone's.
    let roles =
        |plan: &mut CreateMeeting| (plan.channel, plan.roles) = (None, vec![id("everyone")]);
    let party = hall.plan(&mira, roles).await;
    let found = hall.ask(&sam, &all).await.unwrap();
    assert_eq!(found.iter().map(|m| &m.id).collect::<Vec<_>>(), [&party]);
    assert!(found[0].invited);
    let change: MeetingChange = event(&mut socket, "meeting").await;
    assert_eq!(change.meeting.unwrap().id, party);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_list_has_no_gaps_for_what_is_hidden() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, sam) = (hall.person("mira").await, hall.person("sam").await);
    let seen = hall.plan(&mira, |_| {}).await;
    hall.sql(
        "INSERT INTO meetings (id, title, starts_at, lead_minutes, channel_id, invite_only,
            created_by, status, created_at, updated_at)
         SELECT 'm' || n, title, starts_at + n, 5, 'den', false, 'mira', 'ended', 1, 1
         FROM meetings, generate_series(1, 450) n",
    )
    .await;
    let list = |limit| ListMeetings {
        from: None,
        until: None,
        after: None,
        limit: Some(limit),
    };
    let found = hall.ask(&sam, &list(1)).await.unwrap();
    assert_eq!(found[0].id, seen);
    assert_eq!(hall.ask(&mira, &list(70)).await.unwrap().len(), 70);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_lose_no_meeting_when_many_start_at_once() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let mira = hall.person("mira").await;
    hall.plan(&mira, |_| {}).await;
    // More than a page at one moment, and some before that.
    hall.sql(
        "INSERT INTO meetings (id, title, starts_at, lead_minutes, channel_id, invite_only,
            created_by, status, created_at, updated_at)
         SELECT 'p' || n, title, CASE WHEN n <= 60 THEN 5000 ELSE 5000 - n END, 5, 'voice', false,
            'mira', 'ended', 1, 1
         FROM meetings, generate_series(1, 65) n",
    )
    .await;
    let (mut found, mut until, mut after) = (Vec::new(), 6000, None);
    loop {
        let list = ListMeetings {
            from: Some(0),
            until: Some(until),
            after,
            limit: Some(25),
        };
        let page = hall.ask(&mira, &list).await.unwrap();
        let Some(last) = page.last() else { break };
        (until, after) = (last.starts_at, Some(last.id.clone()));
        found.extend(
            page.into_iter()
                .map(|meeting| (meeting.starts_at, meeting.id)),
        );
        assert!(found.len() <= 65, "a page came again");
    }
    assert_eq!(found.len(), 65);
    assert!(found.is_sorted_by(|a, b| a > b));
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_meeting_opens_reminds_once_and_ends_with_its_call() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let meeting = hall
        .plan(&mira, |plan| {
            (plan.invite_only, plan.people) = (true, vec![id("theo")])
        })
        .await;
    hall.moments().await;
    let opens_at = hall.now() + 5 * MINUTE;
    assert_eq!(
        hall.try_join(&theo, &meeting).await.unwrap(),
        MeetingEntry::NotOpen { opens_at }
    );
    hall.server.advance(5 * MINUTE - 1);
    hall.both().await;
    assert!(hall.moments().await.is_empty());
    hall.server.advance(1);
    hall.both().await;
    // The reminder, once, although two servers were working.
    assert_eq!(hall.moments().await, ["opened mira,theo"]);
    let (call, generation) = hall.enter(&mira, &meeting).await;
    hall.connect(&mira, &call.id, generation).await;
    let (_, generation) = hall.enter(&theo, &meeting).await;
    hall.run(&theo, &leave(&call.id, generation)).await.unwrap();
    // Alone in it, a host waits for the others for as long as it lasts.
    hall.server.advance(35 * MINUTE - 1);
    hall.both().await;
    assert_eq!(hall.see(&mira, &call.id).await.status, CallStatus::Active);
    hall.server.advance(1);
    hall.both().await;
    let over = hall.see(&mira, &call.id).await;
    assert_eq!(
        (over.status, over.participants.len()),
        (CallStatus::Ended, 0)
    );
    assert_eq!(
        hall.try_join(&theo, &meeting).await.unwrap(),
        MeetingEntry::Ended
    );
    let ended = GetMeeting { meeting };
    let ended = hall.ask(&theo, &ended).await.unwrap();
    assert_eq!((ended.status, ended.call), (MeetingStatus::Ended, None));
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn lost_jobs_are_found_again() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let mira = hall.person("mira").await;
    let meeting = hall.plan(&mira, |_| {}).await;
    hall.moments().await;
    hall.sql("DELETE FROM jobs WHERE kind = 'meetings.turn'")
        .await;
    hall.pass(6 * MINUTE).await;
    assert_eq!(hall.moments().await, ["opened mira"]);
    hall.sql("DELETE FROM jobs WHERE kind = 'meetings.turn'")
        .await;
    hall.pass(36 * MINUTE).await;
    let ended = hall.ask(&mira, &GetMeeting { meeting }).await.unwrap();
    assert_eq!(ended.status, MeetingStatus::Ended);
    hall.close().await;
}

fn leave(call: &Id, generation: i64) -> LeaveCall {
    LeaveCall {
        call: call.clone(),
        generation,
    }
}

fn update(meeting: &Id) -> UpdateMeeting {
    UpdateMeeting {
        meeting: meeting.clone(),
        title: None,
        description: None,
        starts_at: None,
        duration_minutes: None,
        lead_minutes: None,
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
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_moved_meeting_opens_at_its_new_time() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let meeting = hall
        .plan(&mira, |plan| {
            (plan.invite_only, plan.people) = (true, vec![id("theo")])
        })
        .await;
    hall.moments().await;
    let later = UpdateMeeting {
        starts_at: Some(hall.now() + HOUR),
        ..update(&meeting)
    };
    // Seeing it isn't enough to change it.
    assert_eq!(code(hall.run(&theo, &later).await), Code::Denied);
    for answer in hall.twice(&mira, &later).await {
        answer.unwrap();
    }
    assert_eq!(hall.moments().await, ["changed theo"]);
    hall.pass(6 * MINUTE).await;
    assert!(hall.moments().await.is_empty());
    let renamed = UpdateMeeting {
        title: Some("Review".into()),
        ..update(&meeting)
    };
    hall.run(&mira, &renamed).await.unwrap();
    // A new title is no reason to disturb anyone.
    assert!(hall.moments().await.is_empty());
    hall.pass(49 * MINUTE).await;
    assert_eq!(hall.moments().await, ["opened mira,theo"]);

    // Open already, but nobody is there: it can wait again.
    let again = UpdateMeeting {
        starts_at: Some(hall.now() + HOUR),
        ..update(&meeting)
    };
    hall.run(&mira, &again).await.unwrap();
    let look = GetMeeting {
        meeting: meeting.clone(),
    };
    let moved = hall.ask(&theo, &look).await.unwrap();
    assert_eq!(
        (moved.status, moved.title.as_str()),
        (MeetingStatus::Scheduled, "Review")
    );
    let past = UpdateMeeting {
        starts_at: Some(hall.now() - HOUR),
        ..update(&meeting)
    };
    assert_eq!(code(hall.run(&mira, &past).await), Code::Invalid);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_time_that_waited_undoes_no_later_one() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let mira = hall.person("mira").await;
    let start = hall.now() + 24 * HOUR;
    let meeting = hall.plan(&mira, |plan| plan.starts_at = start).await;
    let look = GetMeeting {
        meeting: meeting.clone(),
    };
    // On one device all three were changed without a connection.
    let waited = [
        UpdateMeeting {
            starts_at: Some(start + HOUR),
            before_starts_at: Some(start),
            ..update(&meeting)
        },
        UpdateMeeting {
            duration_minutes: Some(45),
            before_duration_minutes: Some(30),
            ..update(&meeting)
        },
        UpdateMeeting {
            lead_minutes: Some(15),
            before_lead_minutes: Some(5),
            ..update(&meeting)
        },
    ];
    // Meanwhile another host makes something else of them.
    let theirs = UpdateMeeting {
        starts_at: Some(start + 2 * HOUR),
        duration_minutes: Some(60),
        lead_minutes: Some(10),
        ..update(&meeting)
    };
    hall.run(&mira, &theirs).await.unwrap();
    for late in &waited {
        assert_eq!(code(hall.run(&mira, late).await), Code::Conflict);
    }
    let there = hall.ask(&mira, &look).await.unwrap();
    assert_eq!(
        (there.starts_at, there.duration_minutes, there.lead_minutes),
        (start + 2 * HOUR, Some(60), 10)
    );
    // Who has seen that decides, and whoever wants the same is in nobody's way.
    let knows = UpdateMeeting {
        starts_at: Some(start + HOUR),
        before_starts_at: Some(start + 2 * HOUR),
        lead_minutes: Some(10),
        before_lead_minutes: Some(5),
        ..update(&meeting)
    };
    hall.run(&mira, &knows).await.unwrap();
    let there = hall.ask(&mira, &look).await.unwrap();
    assert_eq!(there.starts_at, start + HOUR);

    // No fixed end is something that somebody saw, too.
    let open = hall.plan(&mira, |plan| plan.duration_minutes = None).await;
    let ends = |before| UpdateMeeting {
        duration_minutes: Some(45),
        before_duration_minutes: Some(before),
        ..update(&open)
    };
    assert_eq!(code(hall.run(&mira, &ends(30)).await), Code::Conflict);
    hall.run(&mira, &ends(0)).await.unwrap();
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_is_in_the_call_keeps_their_place_when_the_list_changes() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let meeting = hall
        .plan(&mira, |plan| {
            (plan.channel, plan.people) = (None, vec![id("theo"), id("sam")]);
        })
        .await;
    hall.server.advance(6 * MINUTE);
    hall.jobs().await;
    let (call, _) = hall.enter(&mira, &meeting).await;
    let (_, generation) = hall.enter(&theo, &meeting).await;
    let only = UpdateMeeting {
        people: Some(vec![id("ears")]),
        before_people: Some(vec![id("theo"), id("sam")]),
        ..update(&meeting)
    };
    hall.run(&mira, &only).await.unwrap();
    // An older list would invite them again, and an older title would come back.
    let late = UpdateMeeting {
        people: Some(vec![id("theo"), id("sam"), id("mira")]),
        ..only
    };
    assert_eq!(code(hall.run(&mira, &late).await), Code::Conflict);
    let late = UpdateMeeting {
        title: Some("Review".into()),
        before_title: Some("Another".into()),
        ..update(&meeting)
    };
    assert_eq!(code(hall.run(&mira, &late).await), Code::Conflict);
    assert_eq!(users(&hall.see(&mira, &call.id).await), ["mira", "theo"]);
    // And they can come back, but nobody else from the old list.
    hall.run(&theo, &leave(&call.id, generation)).await.unwrap();
    hall.enter(&theo, &meeting).await;
    let sam = hall.person("sam").await;
    assert_eq!(code(hall.try_join(&sam, &meeting).await), Code::NotFound);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_ends_the_call_and_removes_every_copy() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let sam = hall.person("sam").await;
    let meeting = hall.plan(&mira, |_| {}).await;
    hall.moments().await;
    let copy = |zone: Option<&str>| CopyMeeting {
        meeting: meeting.clone(),
        zone: zone.map(str::to_owned),
    };
    let berlin = copy(Some("Europe/Berlin"));
    assert!(hall.run(&theo, &berlin).await.unwrap());
    assert!(!hall.run(&sam, &berlin).await.unwrap(), "no calendar");
    assert_eq!(
        code(hall.run(&theo, &copy(Some("a b"))).await),
        Code::Invalid
    );
    assert_eq!(hall.moments().await, ["copy theo Plan Europe/Berlin"]);
    let look = GetMeeting {
        meeting: meeting.clone(),
    };
    assert!(hall.ask(&theo, &look).await.unwrap().copied);
    let renamed = UpdateMeeting {
        title: Some("Review".into()),
        ..update(&meeting)
    };
    hall.run(&mira, &renamed).await.unwrap();
    assert_eq!(hall.moments().await, ["copy theo Review Europe/Berlin"]);

    hall.server.advance(6 * MINUTE);
    hall.jobs().await;
    let (call, _) = hall.enter(&theo, &meeting).await;
    hall.moments().await;
    let cancel = CancelMeeting {
        meeting: meeting.clone(),
    };
    for answer in hall.twice(&mira, &cancel).await {
        answer.unwrap();
    }
    assert_eq!(hall.moments().await, ["drop everyone", "cancelled "]);
    assert_eq!(hall.see(&theo, &call.id).await.status, CallStatus::Ended);
    // Once more changes nothing.
    hall.run(&mira, &cancel).await.unwrap();
    assert!(hall.moments().await.is_empty());
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_goes_when_its_owner_may_no_longer_see_the_meeting() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let boss = hall.person("boss").await;
    let meeting = hall
        .plan(&mira, |plan| plan.channel = Some(id("den")))
        .await;
    let copy = CopyMeeting {
        meeting: meeting.clone(),
        zone: Some("Europe/Berlin".into()),
    };
    hall.run(&theo, &copy).await.unwrap();
    hall.run(&mira, &copy).await.unwrap();
    hall.moments().await;
    let remove = RemoveChannelMember {
        channel: id("den"),
        user: id("theo"),
    };
    hall.run(&boss, &remove).await.unwrap();
    hall.jobs().await;
    let moments = hall.moments().await;
    assert!(moments.contains(&"drop theo".to_owned()), "{moments:?}");
    assert!(!moments.contains(&"drop mira".to_owned()), "{moments:?}");
    let left = "SELECT user_id FROM meeting_copies";
    assert_eq!(hall.text(left).await.as_deref(), Some("mira"));
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_watch_that_fails_undoes_the_plan() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let mira = hall.person("mira").await;
    hall.sql("INSERT INTO moments (broken) VALUES (true)").await;
    assert_eq!(
        code(hall.run(&mira, &hall.wish(|_| {})).await),
        Code::Conflict
    );
    assert_eq!(hall.count("SELECT count(*) FROM meetings").await, 0);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn hosts_run_the_call_of_their_meeting() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let (sam, boss) = (hall.person("sam").await, hall.person("boss").await);
    let meeting = hall.plan(&mira, |_| {}).await;
    hall.server.advance(6 * MINUTE);
    hall.jobs().await;
    let (call, _) = hall.enter(&theo, &meeting).await;
    for person in [&sam, &boss] {
        hall.enter(person, &meeting).await;
    }
    let silence = |user: &str| Silence {
        call: call.id.clone(),
        user: id(user),
        silenced: true,
    };
    assert_eq!(code(hall.run(&theo, &silence("sam")).await), Code::Denied);
    hall.run(&mira, &silence("sam")).await.unwrap();
    // Not someone who administers the workspace.
    assert_eq!(code(hall.run(&mira, &silence("boss")).await), Code::Denied);
    // Nor someone whose role stands above theirs.
    hall.sql(
        "INSERT INTO roles (id, name, position, permissions) VALUES ('seniors', 'seniors', 6, 0);
         INSERT INTO member_roles VALUES ('sam', 'seniors')",
    )
    .await;
    let remove = |user: &str, removed| RemoveFromCall {
        call: call.id.clone(),
        user: id(user),
        removed,
    };
    assert_eq!(
        code(hall.run(&mira, &remove("sam", true)).await),
        Code::Denied
    );
    hall.sql("DELETE FROM member_roles WHERE user_id = 'sam'")
        .await;
    hall.run(&mira, &remove("sam", true)).await.unwrap();
    let out = hall.see(&sam, &call.id).await.put_out.unwrap();
    assert_eq!(out.because, PutOutBecause::Removed);
    // The administrator who is there, and whoever planned the meeting.
    assert_eq!(out.ask, [id("boss"), id("mira")]);
    assert_eq!(hall.see(&theo, &call.id).await.put_out, None);
    assert_eq!(code(hall.try_join(&sam, &meeting).await), Code::Denied);
    hall.run(&mira, &remove("sam", false)).await.unwrap();
    hall.enter(&sam, &meeting).await;
    let log = "SELECT count(*) FROM audit_log WHERE actor = 'mira'
        AND action IN ('call.silence', 'call.remove') AND target = 'sam'";
    assert_eq!(hall.count(log).await, 3);
    // Without being in it themselves.
    let end = EndCall {
        call: call.id.clone(),
    };
    hall.run(&mira, &end).await.unwrap();
    assert_eq!(hall.see(&theo, &call.id).await.status, CallStatus::Ended);

    // In any other call they are like everyone.
    let (call, _) = hall.start(&theo, "other").await;
    hall.join(&sam, &call.id).await;
    let silence = Silence {
        call: call.id.clone(),
        user: id("sam"),
        silenced: true,
    };
    assert_eq!(code(hall.run(&mira, &silence).await), Code::Denied);
    let end = EndCall { call: call.id };
    assert_eq!(code(hall.run(&mira, &end).await), Code::Denied);
    hall.close().await;
}

/// Deletes an account, as identity does.
#[derive(Serialize, Deserialize)]
struct Forget {
    user: Id,
}
impl Command for Forget {
    const NAME: &'static str = "test.forget";
    type Output = ();
}
impl Handle for Forget {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        ctx.account_ended(&self.user).await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_account_leaves_no_trace_at_the_door() {
    let forget = || vec![Module::new().command::<Forget>()];
    let Some(hall) = Hall::with(forget).await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let invite = |plan: &mut CreateMeeting| (plan.channel, plan.people) = (None, vec![id("theo")]);
    let meeting = hall.plan(&mira, invite).await;
    let ask = AskToJoin {
        meeting: meeting.clone(),
    };
    hall.run(&theo, &ask).await.unwrap();
    let copy = CopyMeeting {
        meeting,
        zone: Some("Europe/Berlin".into()),
    };
    hall.run(&theo, &copy).await.unwrap();
    hall.moments().await;
    hall.run(&mira, &Forget { user: id("theo") }).await.unwrap();
    assert_eq!(hall.moments().await, ["drop theo"]);
    for table in ["meeting_people", "meeting_waiting", "meeting_copies"] {
        let left = format!("SELECT count(*) FROM {table} WHERE user_id = 'theo'");
        assert_eq!(hall.count(&left).await, 0, "{table}");
    }
    hall.close().await;
}

/// A meeting for `mira` and `theo` in a channel where `sam` is already talking.
async fn busy(hall: &Hall) -> (Id, Id, String) {
    let (mira, sam) = (hall.person("mira").await, hall.person("sam").await);
    let (call, _, token) = hall.arrive(&sam, "voice").await;
    let meeting = hall
        .plan(&mira, |plan| {
            (plan.invite_only, plan.people) = (true, vec![id("theo")]);
            plan.starts_at -= 6 * MINUTE;
        })
        .await;
    // It opens by itself.
    hall.jobs().await;
    (meeting, call, token)
}

fn join(person: &Person, meeting: &Id, claim: Option<Claim>) -> JoinMeeting {
    JoinMeeting {
        meeting: meeting.clone(),
        client: person.client.clone(),
        takeover: false,
        decodes: vec![],
        claim,
    }
}

#[track_caller]
fn in_use(entry: MeetingEntry) -> (Claim, i64, Vec<Id>) {
    match entry {
        MeetingEntry::InUse {
            claim,
            count,
            people,
        } => (claim, count, people),
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_meeting_asks_before_it_puts_anyone_out() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let (meeting, call, token) = busy(&hall).await;
    // Its time has come, and nobody had to go.
    assert_eq!(users(&hall.see(&theo, &call).await), ["sam"]);
    let asked = hall.run(&theo, &join(&theo, &meeting, None)).await.unwrap();
    let (claim, count, people) = in_use(asked);
    assert_eq!((count, people, &claim.call), (1, vec![id("sam")], &call));
    // Nothing has changed, also not the meeting.
    let look = GetMeeting {
        meeting: meeting.clone(),
    };
    assert_eq!(hall.ask(&theo, &look).await.unwrap().call, None);
    assert_eq!(users(&hall.see(&theo, &call).await), ["sam"]);
    assert!(hall.livekit.connect(&token));

    let sam = hall.person("sam").await;
    let mut socket = hall.server.connect(&sam.token).await;
    open::<Calls>(&mut socket, "calls").await;
    let yes = join(&theo, &meeting, Some(claim));
    let entered = hall.twice(&theo, &yes).await;
    let entered = entered.into_iter().next().unwrap().unwrap();
    let entered = Hall::entered(serde_json::from_value(entered).unwrap());
    assert_eq!((&entered.0.id, users(&entered.0)), (&call, vec!["theo"]));
    // Whoever had to go learns why, and whom to ask.
    let told: CallChange = event(&mut socket, "call").await;
    let out = told.call.unwrap().put_out.unwrap();
    assert_eq!(out.because, PutOutBecause::Meeting);
    assert_eq!(out.ask, [id("mira")]);
    hall.jobs().await;
    assert!(!hall.livekit.connect(&token));
    assert_eq!(
        code(hall.run(&sam, &voice(&sam, "voice")).await),
        Code::Denied
    );
    let log = "SELECT count(*) FROM audit_log WHERE action = 'scheduledCall.claim'";
    assert_eq!(hall.count(log).await, 1);

    // A host lets them in after all. Then the reason is gone.
    let ask = AskToJoin {
        meeting: meeting.clone(),
    };
    hall.run(&sam, &ask).await.unwrap();
    let admit = AdmitWaiting {
        meeting: meeting.clone(),
        user: id("sam"),
    };
    hall.run(&mira, &admit).await.unwrap();
    let (_, generation) = hall.enter(&sam, &meeting).await;
    hall.run(&sam, &leave(&call, generation)).await.unwrap();
    assert_eq!(hall.see(&sam, &call).await.put_out, None);
    // Another meeting has to wait for the room.
    let next = hall.plan(&mira, |plan| plan.starts_at -= 9 * MINUTE).await;
    assert_eq!(
        hall.try_join(&theo, &next).await.unwrap(),
        MeetingEntry::Occupied
    );
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_yes_does_not_count_for_someone_who_came_later() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (theo, ears) = (hall.person("theo").await, hall.person("ears").await);
    let (meeting, call, _) = busy(&hall).await;
    let asked = hall.run(&theo, &join(&theo, &meeting, None)).await.unwrap();
    let (claim, ..) = in_use(asked);
    hall.start(&ears, "voice").await;
    let yes = join(&theo, &meeting, Some(claim));
    let (claim, count, people) = in_use(hall.run(&theo, &yes).await.unwrap());
    assert_eq!((count, people), (2, vec![id("sam"), id("ears")]));
    assert_eq!(users(&hall.see(&theo, &call).await), ["sam", "ears"]);
    // Nor for another call in the same channel.
    let elsewhere = Claim {
        call: id("other"),
        ..claim.clone()
    };
    let wrong = join(&theo, &meeting, Some(elsewhere));
    in_use(hall.run(&theo, &wrong).await.unwrap());
    let yes = join(&theo, &meeting, Some(claim));
    Hall::entered(hall.run(&theo, &yes).await.unwrap());
    assert_eq!(users(&hall.see(&theo, &call).await), ["theo"]);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_invited_people_at_once_claim_the_room_once() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, theo) = (hall.person("mira").await, hall.person("theo").await);
    let (meeting, call, _) = busy(&hall).await;
    // Two questions change nothing.
    let (one, two) = (join(&mira, &meeting, None), join(&theo, &meeting, None));
    let asked = tokio::join!(hall.run(&mira, &one), hall.run(&theo, &two));
    let (claim, ..) = in_use(asked.0.unwrap());
    in_use(asked.1.unwrap());
    assert_eq!(users(&hall.see(&theo, &call).await), ["sam"]);
    let one = join(&mira, &meeting, Some(claim.clone()));
    let two = join(&theo, &meeting, Some(claim));
    let entered = tokio::join!(hall.run(&mira, &one), hall.run(&theo, &two));
    let calls = [entered.0.unwrap(), entered.1.unwrap()].map(|entry| Hall::entered(entry).0.id);
    assert_eq!(calls, [call.clone(), call.clone()]);
    let mut there = users(&hall.see(&theo, &call).await)
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    there.sort();
    assert_eq!(there, ["mira", "theo"]);
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn someone_who_joins_while_the_room_is_claimed_is_never_overheard_or_lost() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (theo, ears) = (hall.person("theo").await, hall.person("ears").await);
    let (meeting, call, _) = busy(&hall).await;
    let asked = hall.run(&theo, &join(&theo, &meeting, None)).await.unwrap();
    let (claim, ..) = in_use(asked);
    let (yes, start) = (join(&theo, &meeting, Some(claim)), voice(&ears, "voice"));
    let both = tokio::join!(hall.run(&theo, &yes), hall.run(&ears, &start));
    match both.0.unwrap() {
        // They were faster, so the question comes again.
        MeetingEntry::InUse { count, .. } => {
            assert_eq!(count, 2);
            both.1.unwrap();
        }
        // The meeting was faster, and the door is closed.
        entry => {
            Hall::entered(entry);
            assert_eq!(code(both.1), Code::Denied);
            assert_eq!(users(&hall.see(&theo, &call).await), ["theo"]);
        }
    }
    hall.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_open_meeting_takes_a_busy_room_without_a_question() {
    let Some(hall) = Hall::new().await else {
        return;
    };
    let (mira, sam) = (hall.person("mira").await, hall.person("sam").await);
    let (call, _, _) = hall.arrive(&sam, "voice").await;
    let meeting = hall.plan(&mira, |plan| plan.starts_at -= 9 * MINUTE).await;
    let (same, _) = hall.enter(&mira, &meeting).await;
    assert_eq!((&same.id, users(&same)), (&call, vec!["sam", "mira"]));
    hall.close().await;
}
