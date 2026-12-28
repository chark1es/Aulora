//! What other packages call. The rest is tested in `tests/connections`, whose
//! fakes these tests share.
#[path = "../../tests/connections/google.rs"]
mod google;
#[path = "../../tests/connections/net.rs"]
mod net;
#[path = "../../tests/connections/octo.rs"]
mod octo;
#[path = "../../tests/connections/repeats.rs"]
mod repeats;
#[path = "../../tests/connections/world.rs"]
mod world;

use super::{seams::drive_token, *};
use crate::{
    Error,
    attachments::tests::bucket,
    calendar::{Meeting, drop_meeting, put_meeting},
    github::{link, shared, waiting},
    support,
};
use aulora_api::{
    Code,
    github::{GetPreview, Preview, Reason},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::sync::Mutex;
use world::{HOUR, MINUTE, Person, World};

const GOOGLE: &str = "g-mira";
const MAIN: &str = "mira@example.com";

/// Every review request that notifications heard of, with whose it is.
static HEARD: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

pub(super) fn heard(user: &Id, entry: &str) {
    let news = (user.to_string(), entry.to_owned());
    HEARD.lock().unwrap().push(news);
}

async fn prepared() -> Option<(World, Person)> {
    let world = World::new().await?;
    {
        let mut octo = world.net.octo.lock().unwrap();
        octo.person(1, "mira");
        octo.repo("octo/app", true, &[1]);
        octo.open("octo/app", 2, true, 1, "A change");
        let mut google = world.net.google.lock().unwrap();
        google.person(GOOGLE, MAIN);
        let entry = json!({"summary": "Mira", "timeZone": "UTC", "accessRole": "owner",
            "primary": true});
        google.calendar(MAIN, &[GOOGLE], entry);
    }
    let mira = world.member("mira").await;
    Some((world, mira))
}

#[tokio::test(flavor = "multi_thread")]
async fn drive_gets_a_token_or_the_reason() {
    let Some((world, mira)) = prepared().await else {
        return;
    };
    let state = &world.server.state;
    let drive = Service::GoogleDrive;
    let nobody = Id::new("nobody").unwrap();
    let missing = drive_token(state, &nobody, None).await;
    assert!(matches!(missing, Err(Trouble::NotConnected)));
    world.connect(&mira, drive, Access::Write, GOOGLE).await;
    let id = world.connection(&mira, drive).await.id.unwrap();
    let first = drive_token(state, &id, None).await.ok().unwrap();
    let same = drive_token(state, &id, None).await.ok().unwrap();
    assert_eq!(first.value, same.value);
    // One that Google refused doesn't come back, and an expired one neither.
    let second = drive_token(state, &id, Some(&first.value)).await;
    let second = second.ok().unwrap();
    assert_ne!(first.value, second.value);
    let kept = drive_token(state, &id, Some(&first.value)).await;
    assert_eq!(kept.ok().unwrap().value, second.value);
    world.advance(HOUR);
    let third = drive_token(state, &id, None).await.ok().unwrap();
    assert_ne!(third.value, second.value);

    world.sql("DELETE FROM members").await;
    let outside = drive_token(state, &id, None).await;
    assert!(matches!(outside, Err(Trouble::NotMember)));
    world.member("mira").await;
    {
        let mut google = world.net.google.lock().unwrap();
        google.revoke("drive-client", GOOGLE);
    }
    world.advance(HOUR);
    for _ in 0..2 {
        let lost = drive_token(state, &id, None).await;
        assert!(matches!(lost, Err(Trouble::Lost)));
    }
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_files_package_knows_whose_connection_to_drive_it_is() {
    use crate::files::TokenError;
    let Some((world, mira)) = prepared().await else {
        return;
    };
    let theo = world.member("theo").await;
    let state = &world.server.state;
    // The server's settings have a client for Drive, so the two are joined.
    let grants = state.files().grants().expect("nobody gives tokens");
    let calendar = Service::GoogleCalendar;
    world.connect(&mira, calendar, Access::Read, GOOGLE).await;
    let drive = Service::GoogleDrive;
    // The files that were picked are passed on, and nothing waits for them yet.
    world.connect(&mira, drive, Access::Write, GOOGLE).await;
    let picked = "jobs WHERE kind = 'files.drive.picked'";
    assert_eq!(world.count(picked).await, 1);
    world.drain().await;
    let id = world.connection(&mira, drive).await.id.unwrap();
    let other = world.connection(&mira, calendar).await.id.unwrap();
    let (me, them) = (&mira.caller.user, &theo.caller.user);
    grants.owns(state, me, &id).await.unwrap();
    for (user, connection) in [(them, &id), (me, &other), (me, &Id::new("no").unwrap())] {
        let refused = grants.owns(state, user, connection).await.unwrap_err();
        assert_eq!(refused.code(), Code::NotFound);
    }
    let token = grants.token(state, &id, None).await.unwrap();
    let same = drive_token(state, &id, None).await.ok().unwrap();
    assert_eq!(token, same.value);
    {
        let mut google = world.net.google.lock().unwrap();
        google.revoke("drive-client", GOOGLE);
    }
    world.advance(HOUR);
    let gone = grants.token(state, &id, None).await;
    assert_eq!(gone, Err(TokenError::Revoked));
    assert!(grants.owns(state, me, &id).await.is_err());
    world.server.close().await;
}

async fn as_mira(world: &World, mira: &Person) -> Ctx {
    let caller = Some(mira.caller.clone());
    Ctx::begin(&world.server.state, caller).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_preview_is_shared_once_by_the_one_who_saw_it() {
    let Some((world, mira)) = prepared().await else {
        return;
    };
    world
        .connect(&mira, Service::Github, Access::Write, "1")
        .await;
    let url = "https://github.com/octo/app/pull/2";
    assert!(link(url).is_some());
    let get = GetPreview { url: url.into() };
    let preview: Preview = world.fetch(&mira, &get).await.read();
    let theo = world.member("theo").await;
    let mut ctx = as_mira(&world, &theo).await;
    let refused: Error = shared(&mut ctx, &preview.id).await.unwrap_err();
    assert_eq!(refused.code(), Code::Invalid);
    drop(ctx);
    // A command that fails gives it back.
    let mut ctx = as_mira(&world, &mira).await;
    shared(&mut ctx, &preview.id).await.unwrap();
    drop(ctx);
    let mut ctx = as_mira(&world, &mira).await;
    let found = shared(&mut ctx, &preview.id).await.unwrap();
    assert_eq!(found, preview.shared);
    assert_eq!(
        (found.title.as_str(), found.url.as_str()),
        ("A change", url)
    );
    assert!(shared(&mut ctx, &preview.id).await.is_err());
    ctx.commit().await.unwrap();

    let preview: Preview = world.fetch(&mira, &get).await.read();
    world.advance(10 * MINUTE);
    let mut ctx = as_mira(&world, &mira).await;
    assert!(shared(&mut ctx, &preview.id).await.is_err());
    drop(ctx);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_notification_reads_its_entry_for_its_owner() {
    let Some((world, mira)) = prepared().await else {
        return;
    };
    {
        let mut octo = world.net.octo.lock().unwrap();
        let hers = json!([{"id": 1, "login": "mira"}]);
        octo.change("octo/app", 2, "requested_reviewers", hers);
    }
    world
        .connect(&mira, Service::Github, Access::Write, "1")
        .await;
    world.drain().await;
    let state = &world.server.state;
    let mut db = state.pool().acquire().await.unwrap();
    let entry: String = sqlx::query_scalar("SELECT id FROM github_queue")
        .fetch_one(&mut *db)
        .await
        .unwrap();
    let entry = Id::new(entry).unwrap();
    let found = waiting(state, &mut db, &mira.id, &entry).await.unwrap();
    let found = found.unwrap();
    assert_eq!(found.reason, Reason::ReviewRequested);
    assert_eq!(found.item.title, "A change");
    let theo = world.member("theo").await;
    let other = waiting(state, &mut db, &theo.id, &entry).await.unwrap();
    assert!(other.is_none());
    drop(db);
    world.server.close().await;
}

/// The queue names its entries by a keyed fingerprint, which another key makes
/// anew. That isn't a new review request.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_encryption_key_announces_nothing_again() {
    let Some((world, _)) = prepared().await else {
        return;
    };
    // The news is kept for all tests at once, so this one has its own person.
    let nora = world.member("nora").await;
    let state = &world.server.state;
    let news = || -> Vec<String> {
        let heard = HEARD.lock().unwrap();
        let hers = heard.iter().filter(|(user, _)| user == "nora");
        hers.map(|(_, entry)| entry.clone()).collect()
    };
    let names = async || -> (String, String) {
        sqlx::query_as("SELECT key, id FROM github_queue")
            .fetch_one(state.pool())
            .await
            .unwrap()
    };
    world
        .connect(&nora, Service::Github, Access::Write, "1")
        .await;
    world.drain().await;
    let ask = |number: u64| {
        let mut octo = world.net.octo.lock().unwrap();
        let hers = json!([{"id": 1, "login": "mira"}]);
        octo.change("octo/app", number, "requested_reviewers", hers);
    };
    ask(2);
    world.advance(15 * MINUTE);
    world.drain().await;
    let (before, entry) = names().await;
    assert_eq!(news(), [entry.as_str()]);

    let old = format!(r#"{{"1":{{"AULORA_ENCRYPTION_KEY":"{}"}}}}"#, support::KEY);
    let env = state
        .env()
        .with("AULORA_ENCRYPTION_KEY", &STANDARD.encode([1; 32]))
        .with("AULORA_ENCRYPTION_KEY_VERSION", "2")
        .with("AULORA_RETIRED_KEYS", &old);
    crate::keys::rotate_to(state, &env).await.unwrap();
    world.advance(15 * MINUTE);
    world.drain().await;
    // One entry with a new fingerprint. A notice from before still finds it.
    let (after, same) = names().await;
    assert_ne!(before, after);
    assert_eq!(entry, same);
    let mut db = state.pool().acquire().await.unwrap();
    let id = Id::new(same).unwrap();
    let found = waiting(state, &mut db, &nora.id, &id).await.unwrap();
    assert_eq!(found.unwrap().item.title, "A change");
    drop(db);
    assert_eq!(news(), [entry.as_str()]);

    // A new request is still news.
    {
        let mut octo = world.net.octo.lock().unwrap();
        octo.open("octo/app", 3, true, 1, "Another change");
    }
    ask(3);
    world.advance(15 * MINUTE);
    world.drain().await;
    assert_eq!(news().len(), 2);
    world.server.close().await;
}

fn meeting(title: &str) -> Meeting {
    Meeting {
        id: Id::new("meeting-1").unwrap(),
        title: title.into(),
        description: String::new(),
        url: "https://team.example/meetings/meeting-1".into(),
        starts_at: support::NOW + HOUR,
        ends_at: support::NOW + 2 * HOUR,
        zone: "Europe/Berlin".into(),
    }
}

async fn put(world: &World, mira: &Person, title: &str) -> bool {
    let mut ctx = Ctx::begin(&world.server.state, None).await.unwrap();
    let put = put_meeting(&mut ctx, &mira.id, &meeting(title)).await;
    ctx.commit().await.unwrap();
    put.unwrap()
}

async fn cancel(world: &World) {
    let mut ctx = Ctx::begin(&world.server.state, None).await.unwrap();
    let id = meeting("").id;
    drop_meeting(&mut ctx, &id, None).await.unwrap();
    ctx.commit().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_meeting_has_one_copy_that_follows_it() {
    let Some((world, mira)) = prepared().await else {
        return;
    };
    let calendar = Service::GoogleCalendar;
    assert!(!put(&world, &mira, "Plan").await);
    world.connect(&mira, calendar, Access::Read, GOOGLE).await;
    world.drain().await;
    assert!(!put(&world, &mira, "Plan").await);
    world.connect(&mira, calendar, Access::Write, GOOGLE).await;
    world.drain().await;

    let titles = || -> Vec<String> {
        let google = world.net.google.lock().unwrap();
        google.titles(MAIN)
    };
    // The answer gets lost, and the meeting changes before the next try.
    let lost = net::Fault::AnswerLost;
    world
        .net
        .fail("POST www.googleapis.com/calendar/v3/calendars/mira", lost);
    assert!(put(&world, &mira, "Plan").await);
    world.drain().await;
    assert!(put(&world, &mira, "Plan B").await);
    world.advance(MINUTE);
    world.drain().await;
    assert_eq!(titles(), ["Plan B"]);
    put(&world, &mira, "Plan C").await;
    world.drain().await;
    assert_eq!(titles(), ["Plan C"]);
    let range = aulora_api::calendar::Events {
        from: support::NOW,
        to: support::NOW + 3 * HOUR,
    };
    let list: aulora_api::calendar::EventList = world.query(&mira, &range).await.read();
    assert_eq!(list.events.len(), 1);
    assert_eq!(list.events[0].meeting, Some(meeting("").id));

    cancel(&world).await;
    world.drain().await;
    assert!(titles().is_empty());
    assert_eq!(world.count("calendar_meetings").await, 0);

    // While the addon is off, the copy waits.
    world.switch(&mira, Addon::Calendar, false).await;
    assert!(put(&world, &mira, "Later").await);
    world.drain().await;
    assert!(titles().is_empty());
    world.switch(&mira, Addon::Calendar, true).await;
    world.drain().await;
    assert_eq!(titles(), ["Later"]);
    cancel(&world).await;
    world.drain().await;
    assert!(titles().is_empty());

    // Whoever deletes the copy keeps the meeting, and gets no new copy.
    put(&world, &mira, "Again").await;
    world.drain().await;
    assert_eq!(titles(), ["Again"]);
    let event: String = sqlx::query_scalar("SELECT event_id FROM calendar_meetings")
        .fetch_one(world.server.state.pool())
        .await
        .unwrap();
    world.net.google.lock().unwrap().remove(MAIN, &event);
    world.advance(HOUR);
    world.drain().await;
    assert_eq!(world.count("calendar_meetings").await, 0);
    assert!(titles().is_empty());
    world.server.close().await;
}
