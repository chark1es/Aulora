//! Meetings of Aulora in people's own calendars, from the command to Google.
use super::{
    net::Fault,
    support::call,
    world::{HOUR, MINUTE, Person, World},
};
use aulora_api::{
    Command, Id,
    access::RemoveChannelMember,
    calendar::{Delete, EventList, Events, Reach},
    connections::{Access, Service},
    meetings::{CancelMeeting, CopyMeeting, CreateMeeting, GetMeeting, Meeting, UpdateMeeting},
};
use aulora_backend::{Settings, State, execute, modules, run_next, start};
use serde_json::{Value, json};

const CALENDAR: Service = Service::GoogleCalendar;
const MIRA: &str = "mira@example.com";
const THEO: &str = "theo@example.com";

fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}

/// `mira` plans meetings in `den`, which only `theo` and `mira` are in. Both have
/// connected their calendar. `owner` owns the workspace.
async fn prepared() -> Option<(World, Person, Person)> {
    let world = World::new().await?;
    let (mira, theo) = (world.member("mira").await, world.member("theo").await);
    world.member("owner").await;
    // ViewChannel, Connect and ViewScheduledCalls, and for planners ScheduleCalls.
    let (everyone, planner) = (1_i64 | 1 << 23 | 1 << 49, 1_i64 << 47);
    for sql in [
        "UPDATE members SET owner = true WHERE user_id = 'owner'".to_owned(),
        "UPDATE workspace SET settings = '{\"addons\": [\"scheduledCalls\", \"calendar\"]}'"
            .to_owned(),
        format!("UPDATE roles SET permissions = {everyone} WHERE id = 'everyone'"),
        format!(
            "INSERT INTO roles (id, name, position, permissions)
             VALUES ('planners', 'planners', 1, {planner})"
        ),
        "INSERT INTO member_roles VALUES ('mira', 'planners')".to_owned(),
        "INSERT INTO channels (id, kind, private, created_at) VALUES ('den', 'voice', true, 1)"
            .to_owned(),
        "INSERT INTO channel_members (channel_id, user_id, joined_at)
         VALUES ('den', 'mira', 1), ('den', 'theo', 1)"
            .to_owned(),
    ] {
        world.sql(&sql).await;
    }
    for (account, address, person) in [("g-mira", MIRA, &mira), ("g-theo", THEO, &theo)] {
        {
            let mut google = world.net.google.lock().unwrap();
            google.person(account, address);
            let entry = json!({"summary": "Own", "timeZone": "UTC", "accessRole": "owner",
                "primary": true});
            google.calendar(address, &[account], entry);
        }
        world
            .connect(person, CALENDAR, Access::Write, account)
            .await;
    }
    world.drain().await;
    Some((world, mira, theo))
}

impl World {
    /// What someone sees in their calendar at Google.
    fn titles(&self, address: &str) -> Vec<String> {
        self.net.google.lock().unwrap().titles(address)
    }

    async fn plan(&self, mira: &Person) -> Id {
        let plan = CreateMeeting {
            title: "Plan".into(),
            description: "Bring notes".into(),
            starts_at: self.server.now() + 10 * HOUR,
            duration_minutes: Some(60),
            lead_minutes: None,
            channel: Some(id("den")),
            people: Vec::new(),
            roles: Vec::new(),
            invite_only: false,
        };
        self.command(mira, &plan).await.read()
    }

    async fn copy(&self, person: &Person, meeting: &Id) -> bool {
        let copy = CopyMeeting {
            meeting: meeting.clone(),
            zone: Some("Europe/Berlin".into()),
        };
        let kept = self.command(person, &copy).await.read();
        self.drain().await;
        kept
    }

    async fn rename(&self, mira: &Person, meeting: &Id, title: &str) {
        self.command(mira, &rename(meeting, title)).await.ok();
        self.drain().await;
    }

    /// The ID of this person's copy at Google.
    async fn event(&self, person: &str, meeting: &Id) -> String {
        sqlx::query_scalar(
            "SELECT event_id FROM calendar_meetings WHERE user_id = $1 AND meeting_id = $2",
        )
        .bind(person)
        .bind(meeting.as_str())
        .fetch_one(self.server.state.pool())
        .await
        .unwrap()
    }

    /// Mira's copy, as Google has it.
    fn there(&self, event: &str) -> Value {
        let google = self.net.google.lock().unwrap();
        google.event(MIRA, event).unwrap()
    }

    /// Mira writes this into it at Google.
    fn write(&self, event: &str, name: &str, value: Value) {
        let mut own = self.there(event);
        own[name] = value;
        self.net.google.lock().unwrap().put(MIRA, event, own);
    }

    /// Long enough for a second try.
    async fn settle(&self) {
        for _ in 0..3 {
            self.drain().await;
            self.advance(5 * MINUTE);
        }
    }

    async fn is_copied(&self, person: &Person, meeting: &Id) -> bool {
        let look = GetMeeting {
            meeting: meeting.clone(),
        };
        let seen: Meeting = self.query(person, &look).await.read();
        seen.copied
    }
}

fn rename(meeting: &Id, title: &str) -> UpdateMeeting {
    UpdateMeeting {
        meeting: meeting.clone(),
        title: Some(title.into()),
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
async fn a_copy_follows_its_meeting_until_it_is_cancelled() {
    let Some((world, mira, theo)) = prepared().await else {
        return;
    };
    let meeting = world.plan(&mira).await;
    assert!(world.titles(MIRA).is_empty(), "nobody asked for a copy");
    assert!(world.copy(&mira, &meeting).await && world.copy(&theo, &meeting).await);
    assert!(world.is_copied(&theo, &meeting).await);
    for address in [MIRA, THEO] {
        assert_eq!(world.titles(address), ["Plan"]);
    }
    // Asking again makes no second one.
    assert!(world.copy(&mira, &meeting).await);
    assert_eq!(world.titles(MIRA), ["Plan"]);

    let later = UpdateMeeting {
        starts_at: Some(world.server.now() + 12 * HOUR),
        ..rename(&meeting, "Review")
    };
    world.command(&mira, &later).await.ok();
    world.drain().await;
    for address in [MIRA, THEO] {
        assert_eq!(world.titles(address), ["Review"]);
    }
    let event: String = sqlx::query_scalar("SELECT event_id FROM calendar_meetings LIMIT 1")
        .fetch_one(world.server.state.pool())
        .await
        .unwrap();
    let google = |address: &str| {
        let google = world.net.google.lock().unwrap();
        google.event(address, &event)
    };
    let stored = google(MIRA).or_else(|| google(THEO)).unwrap().to_string();
    // Its place is where one joins, and there is no secret in it.
    assert!(stored.contains(meeting.as_str()) && stored.contains("Bring notes"));
    assert!(!stored.contains("agu_"), "{stored}");

    let without = CopyMeeting {
        meeting: meeting.clone(),
        zone: None,
    };
    world.command(&theo, &without).await.ok();
    world.drain().await;
    assert_eq!((world.titles(MIRA).len(), world.titles(THEO).len()), (1, 0));
    world.command(&mira, &CancelMeeting { meeting }).await.ok();
    world.drain().await;
    assert!(world.titles(MIRA).is_empty());
    assert_eq!(world.count("calendar_meetings").await, 0);
    assert_eq!(world.count("meeting_copies").await, 0);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_loses_the_channel_loses_the_copy() {
    let Some((world, mira, theo)) = prepared().await else {
        return;
    };
    let meeting = world.plan(&mira).await;
    world.copy(&mira, &meeting).await;
    world.copy(&theo, &meeting).await;
    let owner = world.session("owner").await;
    // Only someone in a private channel may put others out of it.
    world
        .sql("INSERT INTO channel_members (channel_id, user_id, joined_at) VALUES ('den', 'owner', 1)")
        .await;
    let remove = RemoveChannelMember {
        channel: id("den"),
        user: id("theo"),
    };
    world.command(&owner, &remove).await.ok();
    world.drain().await;
    assert!(world.titles(THEO).is_empty());
    assert_eq!(world.titles(MIRA), ["Plan"]);
    // Nor does a later change bring it back.
    world.rename(&mira, &meeting, "Secret").await;
    assert!(world.titles(THEO).is_empty());
    assert_eq!(world.titles(MIRA), ["Secret"]);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_that_someone_deleted_does_not_come_back() {
    let Some((world, mira, _)) = prepared().await else {
        return;
    };
    let meeting = world.plan(&mira).await;
    world.copy(&mira, &meeting).await;
    let event: String = sqlx::query_scalar("SELECT event_id FROM calendar_meetings")
        .fetch_one(world.server.state.pool())
        .await
        .unwrap();
    world.net.google.lock().unwrap().remove(MIRA, &event);
    world.advance(HOUR);
    world.drain().await;
    assert!(!world.is_copied(&mira, &meeting).await);
    world.rename(&mira, &meeting, "Review").await;
    assert!(world.titles(MIRA).is_empty());
    // Unless they ask for it.
    assert!(world.copy(&mira, &meeting).await);
    assert_eq!(world.titles(MIRA), ["Review"]);
    world.server.close().await;
}

/// Whatever somebody writes into their own copy at Google is theirs.
#[tokio::test(flavor = "multi_thread")]
async fn what_someone_writes_into_their_copy_stays() {
    let Some((world, mira, theo)) = prepared().await else {
        return;
    };
    let meeting = world.plan(&mira).await;
    world.copy(&mira, &meeting).await;
    world.copy(&theo, &meeting).await;
    let event: String =
        sqlx::query_scalar("SELECT event_id FROM calendar_meetings WHERE user_id = 'mira'")
            .fetch_one(world.server.state.pool())
            .await
            .unwrap();
    let there = || {
        world
            .net
            .google
            .lock()
            .unwrap()
            .event(MIRA, &event)
            .unwrap()
    };
    let write = |name: &str, text: &str| {
        let mut own = there();
        own[name] = text.into();
        world.net.google.lock().unwrap().put(MIRA, &event, own);
    };
    write("description", "Take the blue folder");
    write("colorId", "7");
    // The time and the title still follow, also if an answer gets lost and more comes after it.
    world.net.fail("PATCH ", Fault::AnswerLost);
    world.rename(&mira, &meeting, "Review").await;
    let later = UpdateMeeting {
        starts_at: Some(world.server.now() + 12 * HOUR),
        ..rename(&meeting, "Retro")
    };
    world.command(&mira, &later).await.ok();
    for _ in 0..3 {
        world.drain().await;
        world.advance(5 * MINUTE);
    }
    let now = there();
    assert_eq!(now["summary"], "Retro");
    assert_eq!(now["description"], "Take the blue folder");
    assert_eq!(now["colorId"], "7");
    let start = jiff::Timestamp::from_millisecond(later.starts_at.unwrap()).unwrap();
    let there_at: jiff::Timestamp = now["start"]["dateTime"].as_str().unwrap().parse().unwrap();
    assert_eq!(there_at.as_second(), start.as_second());
    assert_eq!(world.titles(THEO), ["Retro"]);

    // The meeting goes, and only the copy in which nobody has written goes with it.
    world.command(&mira, &CancelMeeting { meeting }).await.ok();
    world.drain().await;
    assert_eq!(there()["description"], "Take the blue folder");
    assert!(world.titles(THEO).is_empty());
    assert_eq!(world.count("calendar_meetings").await, 0);
    world.server.close().await;
}

/// The old title is what Aulora wrote once too, but somebody has written it since.
#[tokio::test(flavor = "multi_thread")]
async fn whoever_sets_a_title_back_keeps_it_if_an_answer_was_lost() {
    let Some((world, mira, _)) = prepared().await else {
        return;
    };
    let meeting = world.plan(&mira).await;
    world.copy(&mira, &meeting).await;
    let event = world.event("mira", &meeting).await;
    world.net.fail("PATCH ", Fault::AnswerLost);
    world.rename(&mira, &meeting, "Review").await;
    assert_eq!(world.there(&event)["summary"], "Review", "it arrived");
    world.write(&event, "summary", "Plan".into());
    world.settle().await;
    assert_eq!(world.there(&event)["summary"], "Plan");
    world.rename(&mira, &meeting, "Retro").await;
    assert_eq!(world.there(&event)["summary"], "Plan");

    // If it never arrived, nobody has set anything back, and a color changes nothing.
    let meeting = world.plan(&mira).await;
    world.copy(&mira, &meeting).await;
    let event = world.event("mira", &meeting).await;
    world.net.fail("PATCH ", Fault::Lost);
    world.rename(&mira, &meeting, "Review").await;
    assert_eq!(world.there(&event)["summary"], "Plan", "it never arrived");
    world.write(&event, "colorId", "7".into());
    world.settle().await;
    assert_eq!(world.there(&event)["summary"], "Review");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_that_someone_has_built_on_keeps_its_times_and_stays() {
    let Some((world, mira, _)) = prepared().await else {
        return;
    };
    let mut made = Vec::new();
    for _ in 0..4 {
        let meeting = world.plan(&mira).await;
        world.copy(&mira, &meeting).await;
        let event = world.event("mira", &meeting).await;
        made.push((meeting, event));
    }
    let [weekly, invited, filed, colored] = made.try_into().unwrap();
    // It is every week, and one of these times has a name of its own.
    let start = world.there(&weekly.1)["start"].clone();
    let mut one = world.there(&weekly.1);
    one["summary"] = "Mine".into();
    one["recurringEventId"] = weekly.1.as_str().into();
    one["originalStartTime"] = start.clone();
    let rule = json!(["RRULE:FREQ=WEEKLY;COUNT=3"]);
    world.write(&weekly.1, "recurrence", rule.clone());
    let single = format!("{}_1", weekly.1);
    world.net.google.lock().unwrap().put(MIRA, &single, one);
    let guests = json!([{"email": "liv@elsewhere.example", "responseStatus": "needsAction"}]);
    world.write(&invited.1, "attendees", guests.clone());
    let files = json!([{"fileUrl": "https://drive.google.com/x", "title": "Agenda"}]);
    world.write(&filed.1, "attachments", files.clone());
    world.write(&colored.1, "colorId", "7".into());

    let later = UpdateMeeting {
        starts_at: Some(world.server.now() + 12 * HOUR),
        ..rename(&weekly.0, "Review")
    };
    world.command(&mira, &later).await.ok();
    world.settle().await;
    let now = world.there(&weekly.1);
    assert_eq!((&now["summary"], &now["start"]), (&json!("Review"), &start));
    assert_eq!(world.there(&single)["summary"], "Mine");

    for (meeting, _) in [&weekly, &invited, &filed, &colored] {
        let cancel = CancelMeeting {
            meeting: meeting.clone(),
        };
        world.command(&mira, &cancel).await.ok();
    }
    world.settle().await;
    assert_eq!(world.there(&weekly.1)["recurrence"], rule);
    assert_eq!(world.there(&single)["summary"], "Mine");
    assert_eq!(world.there(&invited.1)["attendees"], guests);
    assert_eq!(world.there(&filed.1)["attachments"], files);
    assert_eq!(world.there(&colored.1)["status"], "cancelled");
    assert_eq!(world.count("calendar_meetings").await, 0);
    // They have no meeting any more, so they are Mira's to change here too.
    let range = Events {
        from: world.server.now(),
        to: world.server.now() + 30 * 24 * HOUR,
    };
    let list: EventList = world.query(&mira, &range).await.read();
    let kept: Vec<_> = list
        .events
        .iter()
        .filter(|one| [&weekly.1, &invited.1, &filed.1].contains(&&one.event))
        .collect();
    assert!(kept.len() >= 3, "{kept:?}");
    assert!(kept.iter().all(|one| one.meeting.is_none() && one.editable));
    let own = kept.iter().find(|one| one.event == filed.1).unwrap();
    let delete = Delete {
        calendar: own.calendar.clone(),
        event: own.event.clone(),
        version: own.version.clone(),
        series_version: None,
        notify: false,
        reach: Reach::One,
        at: None,
    };
    world.command(&mira, &delete).await.ok();
    world.drain().await;
    assert_eq!(world.there(&filed.1)["status"], "cancelled");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_waits_for_a_grant_that_was_taken_away() {
    let Some((world, mira, _)) = prepared().await else {
        return;
    };
    let meeting = world.plan(&mira).await;
    world.copy(&mira, &meeting).await;
    // At Google, where Aulora isn't asked.
    world
        .net
        .google
        .lock()
        .unwrap()
        .revoke("calendar-client", "g-mira");
    world.advance(HOUR);
    world.rename(&mira, &meeting, "Plan B").await;
    // The first change finds it out, and the second knows.
    world.rename(&mira, &meeting, "Plan C").await;
    assert_eq!(world.titles(MIRA), ["Plan"]);
    assert!(world.is_copied(&mira, &meeting).await);
    world
        .connect(&mira, CALENDAR, Access::Write, "g-mira")
        .await;
    world.drain().await;
    assert_eq!(world.titles(MIRA), ["Plan C"]);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_disconnected_calendar_keeps_what_it_has() {
    let Some((world, mira, _)) = prepared().await else {
        return;
    };
    let meeting = world.plan(&mira).await;
    world.copy(&mira, &meeting).await;
    world.disconnect(&mira, CALENDAR).await;
    world.drain().await;
    assert!(!world.is_copied(&mira, &meeting).await);
    world.rename(&mira, &meeting, "Review").await;
    assert_eq!(world.titles(MIRA), ["Plan"]);
    assert!(!world.copy(&mira, &meeting).await, "there is no calendar");
    assert!(!world.is_copied(&mira, &meeting).await);
    world.server.close().await;
}

async fn on<C: Command>(state: &State, person: &Person, op: &str, command: &C) {
    let call = call(op, state.now(), command);
    execute(state, &person.caller, &call).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restored_copy_of_the_server_writes_to_no_calendar() {
    let Some((world, mira, _)) = prepared().await else {
        return;
    };
    let kept = world.plan(&mira).await;
    let cancelled = world.plan(&mira).await;
    world.copy(&mira, &kept).await;
    world.copy(&mira, &cancelled).await;
    let requests = world.net.lines("").len();
    // The same database and settings, at another address.
    let real = &world.server.state;
    let settings = Settings {
        origin: "https://copy.example".into(),
        ..real.settings().clone()
    };
    let started = start(real.pool().clone(), settings, modules()).await;
    let (_, restored) = started.unwrap();
    on(&restored, &mira, "copy-1", &rename(&kept, "Only here")).await;
    on(
        &restored,
        &mira,
        "copy-2",
        &CancelMeeting { meeting: cancelled },
    )
    .await;
    for _ in 0..5 {
        while run_next(&restored).await.unwrap() {}
        world.advance(MINUTE);
    }
    assert_eq!(world.titles(MIRA), ["Plan", "Plan"]);
    assert_eq!(
        world.net.lines("").len(),
        requests,
        "nothing was even asked"
    );
    let waiting = "calendar_meetings WHERE written < wanted";
    assert_eq!(world.count(waiting).await, 2);
    world.server.close().await;
}
