use super::{
    net::{Answer as Reply, Fault},
    world::{DAY, HOUR, MINUTE, Person, World},
};
use aulora_api::{
    Id,
    access::Addon,
    calendar::*,
    connections::{Access, Service, State},
};
use aulora_backend::run_next;
use serde_json::{Value, json};

pub const MIRA: &str = "g-mira";
pub const MAIN: &str = "mira@example.com";
pub const TEAM: &str = "team@group.calendar.example";
pub const BOSS: &str = "busy@example.com";

pub fn at(text: &str) -> i64 {
    let time: jiff::Timestamp = text.parse().unwrap();
    time.as_millisecond()
}

pub fn hour(title: &str, start: &str) -> Value {
    let start: jiff::Timestamp = start.parse().unwrap();
    let end = jiff::Timestamp::from_second(start.as_second() + 3600).unwrap();
    json!({
        "summary": title,
        "start": {"dateTime": start.to_string(), "timeZone": "Europe/Berlin"},
        "end": {"dateTime": end.to_string(), "timeZone": "Europe/Berlin"},
    })
}

/// The test clock starts on 15 January 2027 at 8:00 in UTC. Mira has a main
/// calendar and reads the team's.
async fn prepared() -> Option<(World, Person)> {
    let world = World::new().await?;
    {
        let mut google = world.net.google.lock().unwrap();
        google.person(MIRA, MAIN);
        google.person("g-theo", "theo@example.com");
        let entry = |name: &str, role: &str, primary: bool| {
            json!({"summary": name, "timeZone": "Europe/Berlin", "accessRole": role,
                "primary": primary, "selected": true, "backgroundColor": "#0088aa"})
        };
        google.calendar(MAIN, &[MIRA], entry("Mira", "owner", true));
        google.calendar(TEAM, &[MIRA, "g-theo"], entry("Team", "reader", false));
        google.calendar(BOSS, &[MIRA], entry("Boss", "freeBusyReader", false));
        google.put(MAIN, "plan1", hour("Planning", "2027-01-18T09:00:00Z"));
        google.put(TEAM, "team1", hour("Team lunch", "2027-01-19T11:00:00Z"));
        // Long over, and not read.
        google.put(MAIN, "old01", hour("Long ago", "2024-01-18T09:00:00Z"));
    }
    let mira = world.member("mira").await;
    Some((world, mira))
}

pub async fn world(access: Access) -> Option<(World, Person)> {
    let (world, mira) = prepared().await?;
    world
        .connect(&mira, Service::GoogleCalendar, access, MIRA)
        .await;
    world.drain().await;
    Some((world, mira))
}

async fn calendars(world: &World, person: &Person) -> Vec<Calendar> {
    world.query(person, &Calendars {}).await.read()
}
pub async fn calendar(world: &World, person: &Person, name: &str) -> Calendar {
    let list = calendars(world, person).await;
    list.into_iter().find(|one| one.name == name).unwrap()
}
/// Everything in the second half of January.
pub async fn events(world: &World, person: &Person) -> Vec<Event> {
    let range = Events {
        from: at("2027-01-15T00:00:00Z"),
        to: at("2027-02-01T00:00:00Z"),
    };
    let list: EventList = world.query(person, &range).await.read();
    list.events
}
pub fn titles(events: &[Event]) -> Vec<&str> {
    let titles = events.iter();
    titles
        .map(|event| event.title.as_deref().unwrap_or("-"))
        .collect()
}

/// Brings the changes that Google has.
pub async fn refresh(world: &World, person: &Person) {
    world.command(person, &Refresh {}).await.ok();
    world.drain().await;
    // The bucket for refreshing fills again.
    world.advance(MINUTE);
}

#[tokio::test(flavor = "multi_thread")]
async fn calendars_and_events_are_read_for_their_owner_alone() {
    let Some((world, mira)) = world(Access::Read).await else {
        return;
    };
    let list = calendars(&world, &mira).await;
    assert_eq!(list.len(), 3);
    assert!(list[0].primary && list[0].role == Role::Owner && list[0].selected);
    assert_eq!(list[0].color.as_deref(), Some("#0088aa"));
    let busy = calendar(&world, &mira, "Boss").await;
    assert_eq!((busy.role, busy.selected), (Role::FreeBusy, true));

    let found = events(&world, &mira).await;
    assert_eq!(titles(&found), ["Planning", "Team lunch"]);
    // Her own can be changed. What she only reads can't.
    assert_eq!((found[0].editable, found[1].editable), (true, false));
    let When::Time { zone, .. } = &found[0].start else {
        panic!("a whole day");
    };
    assert_eq!(zone, "Europe/Berlin");
    let theo = world.member("theo").await;
    assert!(calendars(&world, &theo).await.is_empty());
    assert!(events(&world, &theo).await.is_empty());
    let foreign = Select {
        calendar: list[0].id.clone(),
        selected: false,
    };
    world.command(&theo, &foreign).await.refused("not_found");
    let long = Events {
        from: 0,
        to: MAX_RANGE_MS + 1,
    };
    world.query(&mira, &long).await.refused("invalid");
    let backwards = Events { from: 1, to: 1 };
    world.query(&mira, &backwards).await.refused("invalid");
    // Titles are private, so the database doesn't show them.
    let leaked = "calendar_events e WHERE to_jsonb(e)::text LIKE '%Planning%'";
    assert_eq!(world.count(leaked).await, 0);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_changes_are_read_after_the_first_time() {
    let Some((world, mira)) = world(Access::Read).await else {
        return;
    };
    let full = world.net.count("timeMin=");
    assert_eq!(full, 2);
    {
        let mut google = world.net.google.lock().unwrap();
        google.put(
            MAIN,
            "plan1",
            hour("Planning, moved", "2027-01-20T09:00:00Z"),
        );
        google.put(MAIN, "new01", hour("New", "2027-01-21T09:00:00Z"));
        google.remove(TEAM, "team1");
    }
    refresh(&world, &mira).await;
    let found = events(&world, &mira).await;
    assert_eq!(titles(&found), ["Planning, moved", "New"]);
    assert_eq!(world.net.count("timeMin="), full);
    // Without a word from Google it looks by itself.
    {
        let mut google = world.net.google.lock().unwrap();
        google.remove(MAIN, "new01");
    }
    world.advance(HOUR);
    world.drain().await;
    assert_eq!(titles(&events(&world, &mira).await), ["Planning, moved"]);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_goes_on_where_it_stopped() {
    let Some((world, mira)) = prepared().await else {
        return;
    };
    {
        let mut google = world.net.google.lock().unwrap();
        google.page = Some(2);
        for day in 10..17 {
            let start = format!("2027-01-{}T09:00:00Z", day + 10);
            google.put(MAIN, &format!("many{day}"), hour("One of many", &start));
        }
    }
    world
        .connect(&mira, Service::GoogleCalendar, Access::Read, MIRA)
        .await;
    // The third page of one calendar doesn't arrive.
    world.net.fail("pageToken=page+4", Fault::Lost);
    world.net.fail("pageToken=page%204", Fault::Lost);
    world.drain().await;
    let first = world.net.count("events?maxResults=250&timeMin=");
    world.advance(MINUTE);
    world.drain().await;
    let found = events(&world, &mira).await;
    assert_eq!(found.len(), 9, "{:?}", titles(&found));
    // The first page wasn't read again.
    let lines = world.net.lines("events?maxResults=250&timeMin=");
    assert!(lines.len() > first);
    let starts = lines.iter().filter(|line| !line.contains("pageToken"));
    assert_eq!(starts.count(), 2);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_forgotten_token_reads_everything_again() {
    let Some((world, mira)) = world(Access::Read).await else {
        return;
    };
    {
        let mut google = world.net.google.lock().unwrap();
        google.remove(MAIN, "plan1");
        google.put(MAIN, "new01", hour("New", "2027-01-21T09:00:00Z"));
        google.forget_tokens();
    }
    // The new read breaks off, and the old events are still there.
    world.net.fail("timeMin=", Fault::Lost);
    world.net.fail("timeMin=", Fault::Lost);
    world.command(&mira, &Refresh {}).await.ok();
    world.drain().await;
    let before = events(&world, &mira).await;
    assert_eq!(titles(&before), ["Planning", "Team lunch"]);
    world.advance(MINUTE);
    world.drain().await;
    // What was deleted meanwhile is gone, although Google didn't say so.
    let after = events(&world, &mira).await;
    assert_eq!(titles(&after), ["Team lunch", "New"]);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_series_has_its_exceptions_and_its_local_time() {
    let Some((world, mira)) = world(Access::Read).await else {
        return;
    };
    {
        let mut google = world.net.google.lock().unwrap();
        let mut series = hour("Stand-up", "2027-01-18T08:00:00Z");
        series["recurrence"] = json!(["RRULE:FREQ=DAILY;COUNT=5"]);
        google.put(TEAM, "daily", series);
        let original = |day: &str| json!({"dateTime": format!("2027-01-{day}T08:00:00Z")});
        let mut moved = hour("Stand-up, later", "2027-01-19T15:00:00Z");
        moved["recurringEventId"] = "daily".into();
        moved["originalStartTime"] = original("19");
        google.put(TEAM, "daily_20270119T080000Z", moved);
        let gone = json!({"status": "cancelled", "recurringEventId": "daily",
            "originalStartTime": original("20")});
        google.put(TEAM, "daily_20270120T080000Z", gone);
    }
    refresh(&world, &mira).await;
    let team = calendar(&world, &mira, "Team").await.id;
    let of_series = |found: Vec<Event>| -> Vec<i64> {
        let found = found
            .into_iter()
            .filter(|event| event.calendar == team && event.series.as_deref() == Some("daily"));
        found
            .map(|event| match event.start {
                When::Time { at, .. } => at,
                When::Day { .. } => panic!("a whole day"),
            })
            .collect()
    };
    let expected = [
        at("2027-01-18T08:00:00Z"),
        at("2027-01-19T15:00:00Z"),
        at("2027-01-21T08:00:00Z"),
        at("2027-01-22T08:00:00Z"),
    ];
    assert_eq!(of_series(events(&world, &mira).await), expected);
    // Without the series there are no exceptions either.
    world.net.google.lock().unwrap().remove(TEAM, "daily");
    refresh(&world, &mira).await;
    assert!(of_series(events(&world, &mira).await).is_empty());
    world.server.close().await;
}

/// Whoever may write to a calendar decides what the others' requests cost.
#[tokio::test(flavor = "multi_thread")]
async fn two_thousand_long_series_give_the_earliest_and_say_that_there_is_more() {
    let Some((world, mira)) = world(Access::Read).await else {
        return;
    };
    let first = at("2027-01-16T00:00:00Z");
    let moment = |at: i64| jiff::Timestamp::from_millisecond(at).unwrap();
    {
        let mut google = world.net.google.lock().unwrap();
        for n in 0..2000 {
            let start = first + n * 1000;
            let mut series = hour("Daily", &moment(start).to_string());
            series["description"] = "x".repeat(8 * 1024).into();
            // Half of them name their days.
            let days = (0..80).map(|day| {
                let at = moment(start + day * DAY);
                at.strftime("%Y%m%dT%H%M%SZ").to_string()
            });
            let line = match n % 2 {
                0 => "RRULE:FREQ=DAILY".to_owned(),
                _ => format!("RDATE:{}", days.collect::<Vec<_>>().join(",")),
            };
            series["recurrence"] = json!([line]);
            google.put(TEAM, &format!("long{n:04}"), series);
        }
    }
    refresh(&world, &mira).await;
    let starts = |list: &EventList| -> Vec<i64> {
        let starts = list.events.iter().map(|event| match event.start {
            When::Time { at, .. } => at,
            When::Day { .. } => panic!("a whole day"),
        });
        starts.collect()
    };
    let from = at("2027-02-01T00:00:00Z");
    let all = Events {
        from,
        to: from + MAX_RANGE_MS,
    };
    let list: EventList = world.query(&mira, &all).await.read();
    // 124,000 times of 8 kB each would be a gigabyte.
    assert!(list.more);
    let size = serde_json::to_string(&list).unwrap().len();
    assert!(size <= 4 * 1024 * 1024, "{size}");
    assert!((200..=2000).contains(&list.events.len()));
    let expected: Vec<i64> = (0..)
        .take(list.events.len())
        .map(|n| from + n * 1000)
        .collect();
    assert_eq!(starts(&list), expected);
    let text = |event: &Event| event.description.as_ref().map(String::len);
    assert!(list.events.iter().all(|event| text(event) == Some(8192)));
    // A shorter range has all of it.
    let few = Events {
        from: first,
        to: first + 5000,
    };
    let list: EventList = world.query(&mira, &few).await.read();
    assert_eq!((list.events.len(), list.more), (5, false));
    world.server.close().await;
}

/// Fills the team's calendar beyond what is kept. Nobody asks for these events.
async fn fill(world: &World, count: i64, columns: &str) {
    let filled = format!(
        "INSERT INTO calendar_events (calendar_id, external_id, starts_at, ends_at, recurring,
            cancelled, version, details)
         SELECT c.id, 'fill' || n, {columns} FROM calendars c, generate_series(1::bigint, {count}) n
         WHERE c.external_id = '{TEAM}'"
    );
    assert_eq!(world.sql(&filled).await as i64, count);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_calendar_with_too_much_keeps_what_is_nearest_to_today() {
    let Some((world, mira)) = world(Access::Read).await else {
        return;
    };
    let now = world.server.now();
    // One for each hour, before and after today by turns, far from the days in question.
    let away = format!("(100 * 24 + n) * {HOUR} * (CASE WHEN n % 2 = 0 THEN 1 ELSE -1 END)");
    let columns = format!("{now} + {away}, {now} + {away} + 1, false, false, '', ''");
    fill(&world, 17_000, &columns).await;
    let full = world.net.count("timeMin=");
    let put = |id: &str, title: &str, start: &str| {
        let mut google = world.net.google.lock().unwrap();
        google.put(TEAM, id, hour(title, start));
    };
    put("new01", "New", "2027-01-21T09:00:00Z");
    refresh(&world, &mira).await;
    let stored = "calendar_events e JOIN calendars c ON c.id = e.calendar_id
        WHERE c.external_id = 'team@group.calendar.example'";
    assert_eq!(world.count(stored).await, 16_000);
    // The furthest ones went, on both sides.
    let far = (100 * 24 + 16_000) * HOUR;
    let furthest = format!("{stored} AND abs(e.starts_at - {now}) > {far}");
    assert_eq!(world.count(&furthest).await, 0);
    let shown = events(&world, &mira).await;
    assert_eq!(titles(&shown), ["Planning", "Team lunch", "New"]);
    assert!(calendar(&world, &mira, "Team").await.limited);
    assert!(!calendar(&world, &mira, "Mira").await.limited);
    let late = Events {
        from: at("2030-01-01T00:00:00Z"),
        to: at("2030-02-01T00:00:00Z"),
    };
    let list: EventList = world.query(&mira, &late).await.read();
    // Fewer days wouldn't help, so it says something else than `more`.
    let missing = (list.events.len(), list.more, list.limited);
    assert_eq!(missing, (0, false, true));
    let near = Events {
        from: at("2027-01-15T00:00:00Z"),
        to: at("2027-02-01T00:00:00Z"),
    };
    let list: EventList = world.query(&mira, &near).await.read();
    assert_eq!((list.more, list.limited), (false, false));

    // Changes still come by themselves, and those far away take no place.
    put("new02", "Too late", "2030-01-21T09:00:00Z");
    put("new01", "Moved away", "2031-01-21T09:00:00Z");
    put("new03", "Near", "2027-01-22T09:00:00Z");
    refresh(&world, &mira).await;
    let shown = events(&world, &mira).await;
    assert_eq!(titles(&shown), ["Planning", "Team lunch", "Near"]);
    let far = format!("{stored} AND e.external_id IN ('new01', 'new02')");
    assert_eq!(world.count(&far).await, 0);
    assert_eq!(world.net.count("timeMin="), full);

    // After a week it is read anew. By now it has only a few.
    world.advance(8 * DAY);
    refresh(&world, &mira).await;
    let again = world.net.count("timeMin=");
    assert!(again > full);
    refresh(&world, &mira).await;
    assert_eq!(world.net.count("timeMin="), again);
    assert!(!calendar(&world, &mira, "Team").await.limited);
    let list: EventList = world.query(&mira, &late).await.read();
    assert_eq!(titles(&list.events), ["Too late"]);
    assert_eq!((list.more, list.limited), (false, false));
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn long_events_and_series_have_limits_too() {
    let Some((world, mira)) = world(Access::Read).await else {
        return;
    };
    let now = world.server.now();
    // 60 single ones of a MiB each, a year away.
    let at = format!("{now} + (365 + n) * {DAY}");
    let long = format!("{at}, {at} + 1, false, false, '', repeat('x', 1024 * 1024)");
    fill(&world, 60, &long).await;
    {
        let mut google = world.net.google.lock().unwrap();
        google.put(TEAM, "new01", hour("New", "2027-01-21T09:00:00Z"));
    }
    refresh(&world, &mira).await;
    let singles = "calendar_events WHERE external_id LIKE 'fill%' AND NOT recurring";
    assert_eq!(world.count(singles).await, 47);

    // Series that begin next year.
    world
        .sql("DELETE FROM calendar_events WHERE external_id LIKE 'fill%'")
        .await;
    let series = format!("{at}, {at} + 1, true, false, '', ''");
    fill(&world, 4_100, &series).await;
    {
        let mut google = world.net.google.lock().unwrap();
        let mut daily = hour("Stand-up", "2027-01-18T08:00:00Z");
        daily["recurrence"] = json!(["RRULE:FREQ=DAILY;COUNT=2"]);
        google.put(TEAM, "daily", daily);
    }
    refresh(&world, &mira).await;
    let series = "calendar_events WHERE recurring";
    assert_eq!(world.count(series).await, 4_000);
    let shown = events(&world, &mira).await;
    let expected = ["Stand-up", "Planning", "Stand-up", "Team lunch", "New"];
    assert_eq!(titles(&shown), expected);
    assert!(calendar(&world, &mira, "Team").await.limited);
    // Without the calendar there is nothing to say about it.
    let select = Select {
        calendar: calendar(&world, &mira, "Team").await.id,
        selected: false,
    };
    world.command(&mira, &select).await.ok();
    assert!(!calendar(&world, &mira, "Team").await.limited);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_person_shows_up_to_fifty_calendars() {
    let Some((world, mira)) = prepared().await else {
        return;
    };
    {
        let mut google = world.net.google.lock().unwrap();
        for n in 0..60 {
            let entry = json!({"summary": format!("Club {n}"), "timeZone": "Europe/Berlin",
                "accessRole": "reader", "selected": true});
            // Before her own one, in the order of their names.
            google.calendar(&format!("a{n:02}@group.calendar.example"), &[MIRA], entry);
        }
    }
    world
        .connect(&mira, Service::GoogleCalendar, Access::Read, MIRA)
        .await;
    world.drain().await;
    let selected = |list: &[Calendar]| list.iter().filter(|one| one.selected).count();
    let list = calendars(&world, &mira).await;
    assert_eq!((list.len(), selected(&list)), (63, MAX_SELECTED));
    assert!(list[0].primary && list[0].selected);

    let turn = |one: &Calendar, selected| Select {
        calendar: one.id.clone(),
        selected,
    };
    let clubs = || list.iter().filter(|one| one.name.starts_with("Club"));
    let (on, off): (Vec<_>, Vec<_>) = clubs().partition(|one| one.selected);
    let refused = world.command(&mira, &turn(off[0], true)).await;
    refused.refused("invalid");
    let message = refused.body["message"].as_str().unwrap();
    assert!(message.contains("up to 50"), "{message}");
    // One that is on already is no news, and another one makes room.
    world.command(&mira, &turn(on[0], true)).await.ok();
    world.command(&mira, &turn(on[0], false)).await.ok();
    world.command(&mira, &turn(off[0], true)).await.ok();
    world
        .command(&mira, &turn(on[0], true))
        .await
        .refused("invalid");

    // Whoever has more from before keeps them.
    let all = "UPDATE calendars SET selected = true WHERE role = 'reader'";
    world.sql(all).await;
    world.advance(2 * HOUR);
    world.drain().await;
    let list = calendars(&world, &mira).await;
    assert_eq!(selected(&list), 62);
    world.server.close().await;
}

async fn notify(world: &World, headers: &[(&str, &str)]) -> u16 {
    let mut request = world.http.post(world.url("/v2/calendar/notify"));
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    world.send(request).await.status
}

#[tokio::test(flavor = "multi_thread")]
async fn a_notification_brings_the_change_and_channels_are_renewed() {
    let Some((world, mira)) = world(Access::Read).await else {
        return;
    };
    let channels = || world.net.google.lock().unwrap().channels.clone();
    let of_main = || {
        let mut all = channels();
        all.retain(|channel| channel.calendar == MAIN);
        all
    };
    let first = of_main().remove(0);
    assert_eq!(first.address, "https://team.example/v2/calendar/notify");
    // Only a digest of the token is stored.
    let leaked = format!(
        "calendar_channels c WHERE to_jsonb(c)::text LIKE '%{}%'",
        first.token
    );
    assert_eq!(world.count(&leaked).await, 0);
    {
        let mut google = world.net.google.lock().unwrap();
        google.put(MAIN, "new01", hour("New", "2027-01-21T09:00:00Z"));
    }
    let message = |state, token| {
        [
            ("x-goog-channel-id", first.id.as_str()),
            ("x-goog-channel-token", token),
            ("x-goog-resource-id", first.resource.as_str()),
            ("x-goog-resource-state", state),
            ("x-goog-message-number", "7"),
        ]
    };
    let reads = || world.net.count("syncToken=");
    let before = reads();
    assert_eq!(notify(&world, &message("exists", "guess")).await, 404);
    assert_eq!(notify(&world, &[]).await, 404);
    // The first message says nothing about events.
    assert_eq!(notify(&world, &message("sync", &first.token)).await, 204);
    world.drain().await;
    assert_eq!(reads(), before);
    // Three at once, in any order, are one read.
    for _ in 0..3 {
        let sent = notify(&world, &message("exists", &first.token)).await;
        assert_eq!(sent, 204);
    }
    world.drain().await;
    assert_eq!(reads(), before + 1);
    assert_eq!(titles(&events(&world, &mira).await).last(), Some(&"New"));

    // A day before the end there is a new channel, and the old one is stopped.
    for _ in 0..(6 * 24 + 2) {
        world.advance(HOUR);
        world.drain().await;
    }
    let after = of_main();
    assert_eq!(after.len(), 1);
    assert_ne!(after[0].id, first.id);
    assert!(world.net.google.lock().unwrap().stopped.contains(&first.id));
    assert_eq!(notify(&world, &message("exists", &first.token)).await, 404);

    // Leaving stops the channels before the grant goes.
    world.disconnect(&mira, Service::GoogleCalendar).await;
    world.drain().await;
    assert!(channels().is_empty());
    assert_eq!(world.count("calendar_events").await, 0);
    world.server.close().await;
}

/// Stopping many channels can take minutes.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_end_spares_a_connection_that_was_made_meanwhile() {
    let Some((world, mira)) = world(Access::Read).await else {
        return;
    };
    let service = Service::GoogleCalendar;
    world.disconnect(&mira, service).await;
    let held = world.net.hold("/channels/stop", 0);
    let again = async {
        held.has_left().await;
        world.connect(&mira, service, Access::Read, MIRA).await;
        held.arrives();
    };
    tokio::join!(world.drain(), again);
    world.drain().await;
    assert_eq!(world.net.count("oauth2.googleapis.com/revoke"), 0);
    let connection = world.connection(&mira, service).await;
    assert_eq!(connection.state, State::Active);
    assert_eq!(events(&world, &mira).await.len(), 2);
    world.server.close().await;
}

/// The grant is there at Google, and nobody here knows of it yet.
#[tokio::test(flavor = "multi_thread")]
async fn a_grant_that_ended_on_its_way_here_connects_nothing() {
    let Some((world, mira)) = world(Access::Read).await else {
        return;
    };
    let service = Service::GoogleCalendar;
    let live = || {
        let google = world.net.google.lock().unwrap();
        google.live("calendar-client", MIRA)
    };
    world.disconnect(&mira, service).await;
    let visit = world.visit(&mira, service, Access::Read).await;
    let code = format!("code={}", world.agree(service, &visit, MIRA));
    let held = world.net.hold_answer("oauth2.googleapis.com/token");
    let ends = async {
        held.has_left().await;
        world.drain().await;
        held.arrives();
    };
    let (back, ()) = tokio::join!(world.returns(service, &visit, &code), ends);
    assert_eq!(live(), 0);
    assert_eq!(back.get("error").map(String::as_str), Some("auth_expired"));
    assert_eq!(world.count("connection_visits").await, 0);
    // The next one is there to stay.
    world.connect(&mira, service, Access::Read, MIRA).await;
    world.drain().await;
    assert!(live() > 0);
    let connection = world.connection(&mira, service).await;
    assert_eq!(connection.state, State::Active);
    assert_eq!(events(&world, &mira).await.len(), 2);
    world.server.close().await;
}

/// Two people disconnect while the code of one of them is being traded.
#[tokio::test(flavor = "multi_thread")]
async fn a_grant_that_ended_stays_ended_when_another_one_ends_after_it() {
    // Whether it ends before the other one.
    for is_first in [true, false] {
        let Some((world, mira)) = world(Access::Read).await else {
            return;
        };
        let service = Service::GoogleCalendar;
        let theo = world.member("theo").await;
        world.connect(&theo, service, Access::Read, "g-theo").await;
        world.drain().await;
        let mut both = [&mira, &theo];
        if !is_first {
            both.reverse();
        }
        for person in both {
            world.disconnect(person, service).await;
            world.advance(1);
        }
        let own = world.visit(&mira, service, Access::Read).await;
        let code = format!("code={}", world.agree(service, &own, MIRA));
        let held = world.net.hold_answer("oauth2.googleapis.com/token");
        let ends = async {
            held.has_left().await;
            world.drain().await;
            held.arrives();
        };
        let (back, ()) = tokio::join!(world.returns(service, &own, &code), ends);
        let ended = world.net.count("oauth2.googleapis.com/revoke");
        assert!(ended >= 2, "{is_first}: {ended}");
        let error = back.get("error").map(String::as_str);
        assert_eq!(error, Some("auth_expired"), "{is_first}");
        assert_eq!(world.count("connection_visits").await, 0);
        world.server.close().await;
    }
}

/// Somebody else's account ended, and that is no reason to begin again.
#[tokio::test(flavor = "multi_thread")]
async fn a_grant_that_comes_while_others_end_connects() {
    let Some((world, mira)) = world(Access::Read).await else {
        return;
    };
    let service = Service::GoogleCalendar;
    let theo = world.member("theo").await;
    let nina = world.member("nina").await;
    {
        let mut google = world.net.google.lock().unwrap();
        google.person("g-nina", "nina@example.com");
        let entry = json!({"summary": "Nina", "timeZone": "Europe/Berlin", "accessRole": "owner",
            "primary": true, "selected": true, "backgroundColor": "#0088aa"});
        google.calendar("nina@example.com", &["g-nina"], entry);
    }
    world.connect(&nina, service, Access::Read, "g-nina").await;
    world.drain().await;
    let own = world.visit(&theo, service, Access::Read).await;
    let code = format!("code={}", world.agree(service, &own, "g-theo"));
    let held = world.net.hold_answer("oauth2.googleapis.com/token");
    let ends = async {
        held.has_left().await;
        for person in [&mira, &nina] {
            world.disconnect(person, service).await;
        }
        world.drain().await;
        held.arrives();
    };
    let (back, ()) = tokio::join!(world.returns(service, &own, &code), ends);
    assert_eq!(back.get("error"), None, "{back:?}");
    assert_eq!(world.count("connection_visits").await, 1);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_notifications_it_polls() {
    let Some((world, mira)) = prepared().await else {
        return;
    };
    world.net.google.lock().unwrap().no_push = true;
    world
        .connect(&mira, Service::GoogleCalendar, Access::Read, MIRA)
        .await;
    world.drain().await;
    assert_eq!(world.count("calendar_channels").await, 0);
    let asked = world.net.count("/events/watch");
    {
        let mut google = world.net.google.lock().unwrap();
        google.put(MAIN, "new01", hour("New", "2027-01-21T09:00:00Z"));
    }
    world.advance(10 * MINUTE);
    world.drain().await;
    assert_eq!(events(&world, &mira).await.len(), 3);
    // It doesn't ask for them again before tomorrow.
    assert_eq!(world.net.count("/events/watch"), asked);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn losing_a_calendar_or_the_grant_hides_its_events() {
    let Some((world, mira)) = world(Access::Read).await else {
        return;
    };
    world.net.google.lock().unwrap().unshare(TEAM);
    refresh(&world, &mira).await;
    assert_eq!(titles(&events(&world, &mira).await), ["Planning"]);
    assert_eq!(calendars(&world, &mira).await.len(), 2);
    let main = calendar(&world, &mira, "Mira").await;
    let select = |selected| Select {
        calendar: main.id.clone(),
        selected,
    };
    world.command(&mira, &select(false)).await.ok();
    assert!(events(&world, &mira).await.is_empty());
    world.command(&mira, &select(true)).await.ok();
    world.drain().await;
    assert_eq!(events(&world, &mira).await.len(), 1);

    let revoke = || {
        let mut google = world.net.google.lock().unwrap();
        google.revoke("calendar-client", MIRA);
    };
    revoke();
    refresh(&world, &mira).await;
    let connection = world.connection(&mira, Service::GoogleCalendar).await;
    assert_eq!(connection.state, State::Lost);
    assert!(events(&world, &mira).await.is_empty());
    assert_eq!(world.count("calendar_events").await, 0);
    // Nobody asks Google again until she comes back.
    let before = world.net.count("googleapis.com");
    for _ in 0..3 {
        world.advance(DAY);
        world.drain().await;
    }
    assert_eq!(world.net.count("googleapis.com"), before);
    world
        .connect(&mira, Service::GoogleCalendar, Access::Read, MIRA)
        .await;
    world.drain().await;
    let back = calendar(&world, &mira, "Mira").await;
    assert_eq!(back.id, main.id);
    assert_eq!(titles(&events(&world, &mira).await), ["Planning"]);
    world.server.close().await;
}

pub fn draft(title: &str, start: &str) -> Draft {
    let time = |at| When::Time {
        at,
        zone: "Europe/Berlin".into(),
    };
    Draft {
        title: title.into(),
        description: "Bring notes".into(),
        location: "Room 1".into(),
        start: time(at(start)),
        end: time(at(start) + HOUR),
    }
}

pub async fn written(world: &World, person: &Person, id: &Id) -> Written {
    let query = GetWrite { id: id.clone() };
    world.query(person, &query).await.read()
}

#[tokio::test(flavor = "multi_thread")]
async fn writing_needs_its_own_consent() {
    let Some((world, mira)) = world(Access::Read).await else {
        return;
    };
    let main = calendar(&world, &mira, "Mira").await.id;
    let create = Create {
        calendar: main.clone(),
        draft: draft("Review", "2027-01-20T10:00:00Z"),
    };
    world.command(&mira, &create).await.refused("denied");
    world
        .connect(&mira, Service::GoogleCalendar, Access::Write, MIRA)
        .await;
    world.command(&mira, &create).await.ok();
    let team = Create {
        calendar: calendar(&world, &mira, "Team").await.id,
        draft: draft("Review", "2027-01-20T10:00:00Z"),
    };
    world.command(&mira, &team).await.refused("denied");
    let theo = world.member("theo").await;
    world.command(&theo, &create).await.refused("not_found");
    let until = world.server.now() + HOUR;
    world
        .sql(&format!("UPDATE members SET timeout_until = {until}"))
        .await;
    world.command(&mira, &create).await.refused("denied");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_happens_once_whatever_gets_lost() {
    let Some((world, mira)) = world(Access::Write).await else {
        return;
    };
    let main = calendar(&world, &mira, "Mira").await.id;
    let before = world.net.google.lock().unwrap().events(MAIN);
    // Google makes the event, and its answer gets lost.
    world.net.fail(
        "POST www.googleapis.com/calendar/v3/calendars/mira",
        Fault::AnswerLost,
    );
    let create = Create {
        calendar: main.clone(),
        draft: draft("Review", "2027-01-20T10:00:00Z"),
    };
    let made: Write = world.command(&mira, &create).await.read();
    let state = &world.server.state;
    let (one, two) = tokio::join!(run_next(state), run_next(state));
    assert!(one.unwrap() || two.unwrap());
    world.drain().await;
    assert_eq!(written(&world, &mira, &made.id).await, Written::Sending);
    world.advance(MINUTE);
    world.drain().await;
    assert_eq!(written(&world, &mira, &made.id).await, Written::Done);
    assert_eq!(world.net.google.lock().unwrap().events(MAIN), before + 1);
    let find = async |title: &str| {
        let found = events(&world, &mira).await;
        let event = found
            .into_iter()
            .find(|event| event.title.as_deref() == Some(title));
        event.unwrap_or_else(|| panic!("no {title}"))
    };
    let event = find("Review").await;
    assert_eq!(event.event, made.event);

    // The same for a change. The version no longer fits, but the event does.
    world.net.fail("PATCH ", Fault::AnswerLost);
    let update = Update {
        calendar: main.clone(),
        event: event.event.clone(),
        version: event.version.clone(),
        series_version: None,
        draft: draft("Review, longer", "2027-01-20T10:00:00Z"),
        notify: true,
        reach: Reach::One,
        at: None,
    };
    let change: Write = world.command(&mira, &update).await.read();
    world.drain().await;
    world.advance(MINUTE);
    world.drain().await;
    assert_eq!(written(&world, &mira, &change.id).await, Written::Done);
    assert!(world.net.lines("PATCH ")[0].contains("sendUpdates=all"));

    // And for a removal.
    let event = find("Review, longer").await;
    world.net.fail("DELETE ", Fault::AnswerLost);
    let delete = Delete {
        calendar: main,
        event: event.event,
        version: event.version,
        series_version: None,
        notify: false,
        reach: Reach::One,
        at: None,
    };
    let change: Write = world.command(&mira, &delete).await.read();
    world.drain().await;
    world.advance(MINUTE);
    world.drain().await;
    assert_eq!(written(&world, &mira, &change.id).await, Written::Done);
    assert_eq!(world.net.google.lock().unwrap().events(MAIN), before);
    assert_eq!(events(&world, &mira).await.len(), 2);
    let left = "calendar_writes WHERE draft IS NOT NULL";
    assert_eq!(world.count(left).await, 0);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_overwrites_what_they_have_not_seen() {
    let Some((world, mira)) = world(Access::Write).await else {
        return;
    };
    let main = calendar(&world, &mira, "Mira").await.id;
    let seen = events(&world, &mira).await.remove(0);
    let update = |version: &str| Update {
        calendar: main.clone(),
        event: seen.event.clone(),
        version: version.into(),
        series_version: None,
        draft: draft("Mine", "2027-01-20T10:00:00Z"),
        notify: false,
        reach: Reach::One,
        at: None,
    };
    // Changed at Google, and Aulora hasn't heard of it yet.
    {
        let mut google = world.net.google.lock().unwrap();
        google.put(MAIN, "plan1", hour("Theirs", "2027-01-18T09:00:00Z"));
    }
    let change: Write = world.command(&mira, &update(&seen.version)).await.read();
    world.drain().await;
    let failed = written(&world, &mira, &change.id).await;
    assert!(matches!(failed, Written::Failed { .. }), "{failed:?}");
    let event = world.net.google.lock().unwrap().event(MAIN, "plan1");
    assert_eq!(event.unwrap()["summary"], "Theirs");
    // Now it has, so the old version is refused at once.
    let old = world.command(&mira, &update(&seen.version)).await;
    old.refused("conflict");
    let theo = world.member("theo").await;
    let foreign = world.command(&theo, &update("x")).await;
    foreign.refused("not_found");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn events_of_others_are_left_alone() {
    let Some((world, mira)) = world(Access::Write).await else {
        return;
    };
    {
        let mut google = world.net.google.lock().unwrap();
        let mut invited = hour("Invited", "2027-01-25T09:00:00Z");
        invited["organizer"] = json!({"email": "theo@example.com"});
        invited["attendees"] = json!([
            {"email": "theo@example.com", "organizer": true, "responseStatus": "accepted"},
            {"email": MAIN, "self": true, "responseStatus": "tentative"},
        ]);
        google.put(MAIN, "guest", invited.clone());
        invited["summary"] = "Open".into();
        invited["guestsCanModify"] = true.into();
        google.put(MAIN, "open1", invited);
        let mut series = hour("Weekly", "2027-01-26T09:00:00Z");
        series["recurrence"] = json!(["RRULE:FREQ=WEEKLY"]);
        google.put(MAIN, "weekly", series);
        let mut focus = hour("Focus", "2027-01-27T09:00:00Z");
        focus["eventType"] = "focusTime".into();
        google.put(MAIN, "focus", focus);
    }
    refresh(&world, &mira).await;
    let found = events(&world, &mira).await;
    let editable = |title: &str| {
        let event = found
            .iter()
            .find(|event| event.title.as_deref() == Some(title));
        event.unwrap().editable
    };
    assert!(editable("Open") && editable("Weekly"));
    for title in ["Invited", "Focus"] {
        assert!(!editable(title), "{title}");
    }
    let guest = found.iter().find(|event| event.event == "guest").unwrap();
    let own = guest.guests.iter().find(|guest| guest.own).unwrap();
    assert_eq!(own.answer, aulora_api::calendar::Answer::Tentative);
    let delete = Delete {
        calendar: guest.calendar.clone(),
        event: guest.event.clone(),
        version: guest.version.clone(),
        series_version: None,
        notify: false,
        reach: Reach::One,
        at: None,
    };
    world.command(&mira, &delete).await.refused("denied");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_waits_for_a_limit_and_reports_a_refusal() {
    let Some((world, mira)) = world(Access::Write).await else {
        return;
    };
    let create = Create {
        calendar: calendar(&world, &mira, "Mira").await.id,
        draft: draft("Review", "2027-01-20T10:00:00Z"),
    };
    let limited = json!({"error": {"code": 403, "errors": [{"reason": "rateLimitExceeded"}]}});
    world.net.fail(
        "POST www.googleapis.com",
        Fault::Instead(Reply::new(403, limited)),
    );
    let made: Write = world.command(&mira, &create).await.read();
    world.drain().await;
    assert_eq!(written(&world, &mira, &made.id).await, Written::Sending);
    let connection = world.connection(&mira, Service::GoogleCalendar).await;
    assert!(connection.resting_until.is_some());
    world.advance(5 * MINUTE);
    world.drain().await;
    assert_eq!(written(&world, &mira, &made.id).await, Written::Done);

    let no = json!({"error": {"code": 403, "errors": [{"reason": "forbidden"}]}});
    world.net.fail(
        "POST www.googleapis.com",
        Fault::Instead(Reply::new(403, no)),
    );
    let made: Write = world.command(&mira, &create).await.read();
    world.drain().await;
    let failed = written(&world, &mira, &made.id).await;
    assert!(matches!(failed, Written::Failed { .. }), "{failed:?}");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turned_off_calendar_waits_and_loses_nothing() {
    let Some((world, mira)) = world(Access::Write).await else {
        return;
    };
    let main = calendar(&world, &mira, "Mira").await.id;
    let create = Create {
        calendar: main.clone(),
        draft: draft("Later", "2027-01-20T10:00:00Z"),
    };
    let write: Write = world.command(&mira, &create).await.read();
    let channel = world.net.google.lock().unwrap().channels[0].clone();

    world.switch(&mira, Addon::Calendar, false).await;
    {
        let mut google = world.net.google.lock().unwrap();
        google.put(MAIN, "new01", hour("New", "2027-01-21T09:00:00Z"));
    }
    let asked = || world.net.count("google");
    let before = asked();
    let kept = [
        "calendars",
        "calendar_events",
        "calendar_channels",
        "calendar_writes WHERE draft IS NOT NULL",
        "connections WHERE tokens IS NOT NULL",
    ];
    let mut rows = vec![];
    for table in kept {
        rows.push(world.count(table).await);
    }
    assert!(rows.iter().all(|count| *count > 0), "{rows:?}");
    let headers = [
        ("x-goog-channel-id", channel.id.as_str()),
        ("x-goog-channel-token", channel.token.as_str()),
        ("x-goog-resource-id", channel.resource.as_str()),
        ("x-goog-resource-state", "exists"),
    ];
    assert_eq!(notify(&world, &headers).await, 204);
    // Longer than a channel lasts and a finished change is kept.
    for _ in 0..8 {
        world.advance(DAY);
        world.drain().await;
    }
    assert_eq!(asked(), before);
    for (table, count) in kept.iter().zip(rows) {
        assert_eq!(world.count(table).await, count, "{table}");
    }
    let failed = "jobs WHERE kind LIKE 'calendar.%' AND error IS NOT NULL";
    assert_eq!(world.count(failed).await, 0);
    assert_eq!(written(&world, &mira, &write.id).await, Written::Sending);
    let select = Select {
        calendar: main,
        selected: false,
    };
    let range = Events { from: 0, to: 1 };
    world.query(&mira, &Calendars {}).await.refused("denied");
    world.query(&mira, &range).await.refused("denied");
    world.command(&mira, &Refresh {}).await.refused("denied");
    world.command(&mira, &select).await.refused("denied");
    world.command(&mira, &create).await.refused("denied");
    let connection = world.connection(&mira, Service::GoogleCalendar).await;
    assert_eq!(connection.state, State::Unavailable);

    world.switch(&mira, Addon::Calendar, true).await;
    world.drain().await;
    world.advance(MINUTE);
    world.drain().await;
    assert_eq!(written(&world, &mira, &write.id).await, Written::Done);
    let found = events(&world, &mira).await;
    assert_eq!(titles(&found), ["Planning", "Team lunch", "Later", "New"]);
    // The old channel is over, and there is a new one.
    let live = world.server.now();
    let live = format!("calendar_channels WHERE expires_at > {live} AND resource_id IS NOT NULL");
    assert!(world.count(&live).await > 0);
    world.server.close().await;
}
