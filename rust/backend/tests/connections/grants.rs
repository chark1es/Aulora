use super::{
    net::{Answer as Reply, Fault},
    world::{DAY, HOUR, MINUTE, Person, SETTINGS, TX, VERIFIER, World},
};
use aulora_api::{
    Server,
    connections::{Access, Discard, Disconnect, Lost, Service, State},
    github::{Filter, Items, Kind, RefreshQueue},
    identity::DeleteAccount,
};
use aulora_backend::run_next;
use serde_json::{Value, json};
use std::time::Duration;

const MIRA: &str = "7";
const GOOGLE: &str = "g-mira";

/// Mira, with a GitHub account that sees one repository and a Google account.
async fn world() -> Option<(World, Person)> {
    let world = World::new().await?;
    {
        let mut octo = world.net.octo.lock().unwrap();
        octo.person(7, "mira");
        octo.person(8, "other");
        octo.repo("octo/app", true, &[7]);
        octo.open("octo/app", 1, false, 7, "A private title");
        let mut google = world.net.google.lock().unwrap();
        google.person(GOOGLE, "mira@example.com");
        google.person("g-other", "other@example.com");
    }
    let mira = world.member("mira").await;
    Some((world, mira))
}

fn issues() -> Items {
    Items {
        repository: "octo/app".into(),
        kind: Kind::Issue,
        filter: Filter::Open,
        page: 1,
    }
}

async fn state(world: &World, person: &Person, service: Service) -> State {
    world.connection(person, service).await.state
}

#[tokio::test(flavor = "multi_thread")]
async fn someone_connects_and_the_grant_never_shows() {
    let Some((world, mira)) = world().await else {
        return;
    };
    let before = world.connection(&mira, Service::Github).await;
    assert_eq!((before.state, before.id), (State::NotConnected, None));
    let pending = world
        .pending(&mira, Service::Github, Access::Write, MIRA)
        .await;
    assert_eq!(pending["account"], json!({"id": "7", "name": "mira"}));
    // Nothing is connected until the person has seen whose account it is.
    assert_eq!(
        state(&world, &mira, Service::Github).await,
        State::NotConnected
    );
    assert_eq!(world.count("connections").await, 0);
    let mut socket = world.server.connect(&mira.token).await;
    socket.subscribe("user:mira", None).await;
    while !matches!(socket.next().await, Some(Server::Ready { .. })) {}
    world.activate(&mira, &pending).await.ok();
    let Some(Server::Event { kind, data, .. }) = socket.next().await else {
        panic!("no event");
    };
    assert_eq!(
        (kind.as_str(), data),
        ("connection", Some(json!({"service": "github"})))
    );
    let connection = world.connection(&mira, Service::Github).await;
    assert_eq!(connection.state, State::Active);
    assert_eq!(connection.account.unwrap().name, "mira");
    // It works once.
    world.activate(&mira, &pending).await.refused("invalid");
    let stored: Vec<Value> = {
        let sql = "SELECT to_jsonb(c) FROM connections c
             UNION ALL SELECT to_jsonb(v) FROM connection_visits v
             UNION ALL SELECT to_jsonb(j) FROM jobs j UNION ALL SELECT to_jsonb(r) FROM receipts r
             UNION ALL SELECT to_jsonb(e) FROM stream_events e";
        let rows = sqlx::query_scalar(sql).fetch_all(world.server.state.pool());
        rows.await.unwrap()
    };
    let stored = Value::Array(stored).to_string();
    for secret in ["access-", "refresh-", "\"mira@"] {
        assert!(!stored.contains(secret), "{secret} in {stored}");
    }
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_settings_a_service_is_absent() {
    let some = [SETTINGS[0], SETTINGS[4], SETTINGS[5]];
    let Some(world) = World::with(&some).await else {
        return;
    };
    let mira = world.member("mira").await;
    // An ID without its secret is no more than nothing.
    for service in [Service::Github, Service::GoogleDrive] {
        assert_eq!(state(&world, &mira, service).await, State::Unavailable);
        let answer = world.start(&mira, service, Access::Read).await;
        answer.refused("denied");
    }
    let calendar = state(&world, &mira, Service::GoogleCalendar).await;
    assert_eq!(calendar, State::NotConnected);
    world.fetch(&mira, &issues()).await.refused("denied");
    let hook = world.http.post(world.url("/v2/github/webhook"));
    assert_eq!(world.send(hook.body("{}")).await.status, 404);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_way_back_works_once_and_only_in_the_same_browser() {
    let Some((world, mira)) = world().await else {
        return;
    };
    let service = Service::Github;
    let started = world.start(&mira, service, Access::Write).await.ok();
    let url = started.body["url"].as_str().unwrap().to_owned();
    assert_eq!(world.go(&url).await.status, 303);
    // The address was used, so whoever has a copy gets nowhere.
    let again = world.go(&url).await.location.unwrap();
    assert!(again.contains("error=auth_expired"), "{again}");

    let visit = world.visit(&mira, service, Access::Write).await;
    let code = world.agree(service, &visit, MIRA);
    let query = format!("state={}&code={code}", visit.state);
    for cookie in [None, Some("__Host-aulora-visit-0000000000000000=x")] {
        let back = world.come_back(service, cookie, &query).await;
        assert_eq!(back["error"], "state_mismatch");
    }
    let wrong = format!("{}x", visit.cookie);
    let back = world.come_back(service, Some(&wrong), &query).await;
    assert_eq!(back["error"], "state_mismatch");
    // None of that spoiled the visit of the right browser.
    let back = world.come_back(service, Some(&visit.cookie), &query).await;
    assert_eq!(back["tx"], TX);
    let handoff = back["code"].clone();
    let back = world.come_back(service, Some(&visit.cookie), &query).await;
    assert_eq!(back["error"], "state_mismatch");

    // The code is worth nothing without the verifier, or to anyone else.
    let theo = world.member("theo").await;
    let laptop = world.session("mira").await;
    world
        .collect(&mira, &handoff, "guess")
        .await
        .refused("invalid");
    world
        .collect(&theo, &handoff, VERIFIER)
        .await
        .refused("invalid");
    world
        .collect(&laptop, &handoff, VERIFIER)
        .await
        .refused("invalid");
    let pending = world.collect(&mira, &handoff, VERIFIER).await.ok().body;
    // A lost reply costs nothing.
    let same = world.collect(&mira, &handoff, VERIFIER).await.ok().body;
    assert_eq!(pending, same);
    world.activate(&theo, &pending).await.refused("invalid");
    world.activate(&laptop, &pending).await.refused("invalid");
    world.activate(&mira, &pending).await.ok();
    world
        .collect(&mira, &handoff, VERIFIER)
        .await
        .refused("invalid");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_callback_of_another_service_ends_the_visit() {
    let Some((world, mira)) = world().await else {
        return;
    };
    let visit = world
        .visit(&mira, Service::GoogleCalendar, Access::Read)
        .await;
    let query = format!("state={}&code=x", visit.state);
    let back = world
        .come_back(Service::GoogleDrive, Some(&visit.cookie), &query)
        .await;
    assert_eq!(back["error"], "invalid_provider");
    assert_eq!(world.count("connection_visits").await, 0);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_or_waiting_too_long_connects_nothing() {
    let Some((world, mira)) = world().await else {
        return;
    };
    let service = Service::GoogleDrive;
    let visit = world.visit(&mira, service, Access::Write).await;
    let back = world.returns(service, &visit, "error=access_denied").await;
    assert_eq!(back["error"], "auth_cancelled");
    let visit = world.visit(&mira, service, Access::Write).await;
    let code = world.agree(service, &visit, GOOGLE);
    world.advance(10 * MINUTE);
    let back = world
        .returns(service, &visit, &format!("code={code}"))
        .await;
    assert_eq!(back["error"], "auth_expired");
    assert_eq!(world.count("connection_visits").await, 0);
    assert_eq!(world.count("connections").await, 0);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_grant_that_nobody_activates_is_given_back() {
    let Some((world, mira)) = world().await else {
        return;
    };
    let calendar = Service::GoogleCalendar;
    let live = || {
        world
            .net
            .google
            .lock()
            .unwrap()
            .live("calendar-client", GOOGLE)
    };
    let pending = world.pending(&mira, calendar, Access::Read, GOOGLE).await;
    let id = serde_json::from_value(pending["id"].clone()).unwrap();
    assert_eq!(live(), 1);
    world.command(&mira, &Discard { pending: id }).await.ok();
    world.drain().await;
    assert_eq!(live(), 0);

    let late = world.pending(&mira, calendar, Access::Read, GOOGLE).await;
    world.advance(11 * MINUTE);
    world.drain().await;
    assert_eq!(live(), 0);
    world.activate(&mira, &late).await.refused("invalid");
    assert_eq!(world.count("connection_revocations").await, 0);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unticked_permission_connects_nothing() {
    let Some((world, mira)) = world().await else {
        return;
    };
    let service = Service::GoogleCalendar;
    let visit = world.visit(&mira, service, Access::Read).await;
    let code = {
        let mut google = world.net.google.lock().unwrap();
        google.agree(&visit.page, GOOGLE, &["calendar.events.readonly"])
    };
    let back = world
        .returns(service, &visit, &format!("code={code}"))
        .await;
    assert_eq!(back["error"], "scope_missing");
    world.drain().await;
    let live = world
        .net
        .google
        .lock()
        .unwrap()
        .live("calendar-client", GOOGLE);
    assert_eq!((live, world.count("connections").await), (0, 0));
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn another_account_can_not_take_over_a_connection() {
    let Some((world, mira)) = world().await else {
        return;
    };
    world
        .connect(&mira, Service::Github, Access::Write, MIRA)
        .await;
    world.drain().await;
    let before = world.connection(&mira, Service::Github).await;
    let visit = world.visit(&mira, Service::Github, Access::Write).await;
    let code = world.agree(Service::Github, &visit, "8");
    let back = world
        .returns(Service::Github, &visit, &format!("code={code}"))
        .await;
    assert_eq!(back["error"], "wrong_account");
    world.drain().await;
    assert_eq!(world.connection(&mira, Service::Github).await, before);
    let live = |user| world.net.octo.lock().unwrap().live(user);
    assert_eq!((live(8), live(7)), (0, 1));
    world.fetch(&mira, &issues()).await.ok();
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_service_and_each_right_is_asked_for_alone() {
    let Some((world, mira)) = world().await else {
        return;
    };
    let calendar = Service::GoogleCalendar;
    world.connect(&mira, calendar, Access::Read, GOOGLE).await;
    let read = world.connection(&mira, calendar).await;
    assert_eq!(read.access, Some(Access::Read));
    assert_eq!(
        state(&world, &mira, Service::GoogleDrive).await,
        State::NotConnected
    );
    // Writing is asked for later, and the connection stays the same one.
    world.connect(&mira, calendar, Access::Write, GOOGLE).await;
    let write = world.connection(&mira, calendar).await;
    assert_eq!((write.access, &write.id), (Some(Access::Write), &read.id));
    // Asking for less doesn't take anything away.
    world.connect(&mira, calendar, Access::Read, GOOGLE).await;
    let again = world.connection(&mira, calendar).await;
    assert_eq!(again.access, Some(Access::Write));

    world
        .connect(&mira, Service::GoogleDrive, Access::Write, GOOGLE)
        .await;
    assert_eq!(world.count("connection_picks").await, 2);
    // Leaving Drive doesn't touch Calendar, which is another project.
    world.disconnect(&mira, Service::GoogleDrive).await;
    world.drain().await;
    let live = |client| world.net.google.lock().unwrap().live(client, GOOGLE);
    assert_eq!(live("drive-client"), 0);
    assert!(live("calendar-client") > 0);
    assert_eq!(state(&world, &mira, calendar).await, State::Active);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn many_requests_refresh_a_token_once() {
    let Some((world, mira)) = world().await else {
        return;
    };
    world
        .connect(&mira, Service::Github, Access::Write, MIRA)
        .await;
    world.drain().await;
    world.advance(8 * HOUR);
    *world.net.slow_tokens.lock().unwrap() = Some(Duration::from_millis(400));
    let before = world.net.count("/login/oauth/access_token");
    let issues = issues();
    let one = || world.fetch(&mira, &issues);
    // Two refreshes would end each other's token.
    let answers = tokio::join!(one(), one(), one(), one(), run_next(&world.server.state));
    for answer in [answers.0, answers.1, answers.2, answers.3] {
        answer.ok();
    }
    assert_eq!(world.net.count("/login/oauth/access_token"), before + 1);
    assert_eq!(state(&world, &mira, Service::Github).await, State::Active);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refresh_goes_on_after_its_client_went_away() {
    let Some((world, mira)) = world().await else {
        return;
    };
    world
        .connect(&mira, Service::Github, Access::Write, MIRA)
        .await;
    world.drain().await;
    world.advance(8 * HOUR);
    *world.net.slow_tokens.lock().unwrap() = Some(Duration::from_millis(300));
    let issues = issues();
    let gone = tokio::time::timeout(Duration::from_millis(150), world.fetch(&mira, &issues));
    assert!(gone.await.is_err());
    tokio::time::sleep(Duration::from_millis(500)).await;
    // GitHub has replaced the pair. Had it been lost, this would be the end.
    world.fetch(&mira, &issues).await.ok();
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_answer_to_a_refresh_ends_in_a_clear_state() {
    let Some((world, mira)) = world().await else {
        return;
    };
    world
        .connect(&mira, Service::Github, Access::Write, MIRA)
        .await;
    world.drain().await;
    let id = world.connection(&mira, Service::Github).await.id;
    world.advance(8 * HOUR);
    world
        .net
        .fail("/login/oauth/access_token", Fault::AnswerLost);
    world.fetch(&mira, &issues()).await.refused("unavailable");
    assert_eq!(state(&world, &mira, Service::Github).await, State::Active);
    // GitHub has used the refresh token up, and says so.
    world.fetch(&mira, &issues()).await.refused("denied");
    let lost = world.connection(&mira, Service::Github).await;
    assert_eq!((lost.state, lost.lost), (State::Lost, Some(Lost::Revoked)));
    assert_eq!(lost.account.unwrap().name, "mira");
    // From here on nobody asks GitHub again.
    let before = world.net.count("github.com");
    for _ in 0..4 {
        world.advance(HOUR);
        world.drain().await;
    }
    world.fetch(&mira, &issues()).await.refused("denied");
    assert_eq!(world.net.count("github.com"), before);
    // The same account brings the same connection back.
    world
        .connect(&mira, Service::Github, Access::Write, MIRA)
        .await;
    let back = world.connection(&mira, Service::Github).await;
    assert_eq!((back.state, back.id), (State::Active, id));
    world.fetch(&mira, &issues()).await.ok();
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_outage_is_not_a_lost_grant() {
    let Some((world, mira)) = world().await else {
        return;
    };
    world
        .connect(&mira, Service::Github, Access::Write, MIRA)
        .await;
    world.drain().await;
    world.advance(8 * HOUR);
    let down = Reply::new(503, Value::Null);
    world.net.fail("/login/oauth/access_token", Fault::Lost);
    world.fetch(&mira, &issues()).await.refused("unavailable");
    world
        .net
        .fail("/login/oauth/access_token", Fault::Instead(down));
    world.fetch(&mira, &issues()).await.refused("unavailable");
    // A wrong client secret is the operator's to repair.
    let wrong = Reply::ok(json!({"error": "incorrect_client_credentials"}));
    world
        .net
        .fail("/login/oauth/access_token", Fault::Instead(wrong));
    world.fetch(&mira, &issues()).await.refused("unavailable");
    world.fetch(&mira, &issues()).await.ok();
    world.server.close().await;
}

/// The answer to an old request can be the last to arrive.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_refusal_spares_a_new_grant() {
    let Some((world, mira)) = world().await else {
        return;
    };
    world
        .connect(&mira, Service::Github, Access::Write, MIRA)
        .await;
    world.drain().await;
    let place = "/repos/octo/app/issues";
    for _ in 0..2 {
        let refused = Reply::new(401, json!({"message": "Bad credentials"}));
        world.net.fail(place, Fault::Instead(refused));
    }
    // The first refusal brings a new token, and the second would end the grant.
    let held = world.net.hold(place, 1);
    let issues = issues();
    let (late, ()) = tokio::join!(world.fetch(&mira, &issues), async {
        held.has_left().await;
        world
            .connect(&mira, Service::Github, Access::Write, MIRA)
            .await;
        held.arrives();
    });
    late.refused("unavailable");
    assert_eq!(state(&world, &mira, Service::Github).await, State::Active);
    world.fetch(&mira, &issues).await.ok();
    world.server.close().await;
}

/// Whatever the service gives, one request refreshes once.
#[tokio::test(flavor = "multi_thread")]
async fn a_refresh_never_goes_round() {
    let Some((world, mira)) = world().await else {
        return;
    };
    world
        .connect(&mira, Service::Github, Access::Write, MIRA)
        .await;
    world.drain().await;
    let issues = issues();
    let one = || async {
        let before = world.net.count("/login/oauth/access_token");
        let answer = tokio::time::timeout(Duration::from_secs(10), world.fetch(&mira, &issues));
        let answer = answer.await.expect("it goes round");
        let count = world.net.count("/login/oauth/access_token") - before;
        (answer, count)
    };
    // It ends sooner than anybody likes, and works until then.
    world.net.octo.lock().unwrap().lifetime = Some(60);
    world.advance(8 * HOUR);
    let (answer, count) = one().await;
    answer.ok();
    assert_eq!(count, 1);
    // It has ended before it is here.
    world.net.octo.lock().unwrap().lifetime = Some(0);
    let (answer, count) = one().await;
    answer.refused("unavailable");
    assert_eq!(count, 1);
    world.net.octo.lock().unwrap().lifetime = None;
    one().await.0.ok();
    // The one that was refused comes back.
    world.net.octo.lock().unwrap().stuck = true;
    let refused = Reply::new(401, json!({"message": "Bad credentials"}));
    world
        .net
        .fail("/repos/octo/app/issues", Fault::Instead(refused));
    let (answer, count) = one().await;
    answer.refused("unavailable");
    assert_eq!(count, 1);
    assert_eq!(state(&world, &mira, Service::Github).await, State::Active);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_grant_takes_what_it_brought_with_it() {
    let Some((world, mira)) = world().await else {
        return;
    };
    {
        let mut octo = world.net.octo.lock().unwrap();
        octo.change(
            "octo/app",
            1,
            "assignees",
            json!([{"id": 7, "login": "mira"}]),
        );
    }
    world
        .connect(&mira, Service::Github, Access::Write, MIRA)
        .await;
    world.drain().await;
    world.fetch(&mira, &issues()).await.ok();
    assert_eq!(world.count("github_queue").await, 1);
    assert!(world.count("github_cache").await > 0);
    world.net.octo.lock().unwrap().revoke(7);
    world.fetch(&mira, &issues()).await.refused("denied");
    assert_eq!(state(&world, &mira, Service::Github).await, State::Lost);
    assert_eq!(world.count("github_queue").await, 0);
    assert_eq!(world.count("github_cache").await, 0);
    world
        .command(&mira, &RefreshQueue {})
        .await
        .refused("denied");
    // A lost connection can still be thrown away.
    world.disconnect(&mira, Service::Github).await;
    assert_eq!(world.count("connections").await, 0);
    assert_eq!(world.count("connection_revocations").await, 0);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn disconnecting_revokes_at_the_service() {
    let Some((world, mira)) = world().await else {
        return;
    };
    world
        .connect(&mira, Service::Github, Access::Write, MIRA)
        .await;
    world.drain().await;
    // The access token has expired, and GitHub wants one that works.
    world.advance(9 * HOUR);
    world
        .net
        .fail("/grant", Fault::Instead(Reply::new(502, Value::Null)));
    world.disconnect(&mira, Service::Github).await;
    assert_eq!(
        state(&world, &mira, Service::Github).await,
        State::NotConnected
    );
    world.fetch(&mira, &issues()).await.refused("denied");
    world.drain().await;
    assert_eq!(world.net.octo.lock().unwrap().live(7), 1);
    // GitHub was down, so the job tries again with the token that it saved.
    world.advance(MINUTE);
    world.drain().await;
    assert_eq!(world.net.octo.lock().unwrap().live(7), 0);
    assert_eq!(world.count("connection_revocations").await, 0);
    // Again is fine.
    world.disconnect(&mira, Service::Github).await;
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_disconnect_during_a_refresh_gives_the_new_token_back() {
    let Some((world, mira)) = world().await else {
        return;
    };
    world
        .connect(&mira, Service::Github, Access::Write, MIRA)
        .await;
    world.drain().await;
    world.advance(8 * HOUR);
    *world.net.slow_tokens.lock().unwrap() = Some(Duration::from_millis(500));
    let issues = issues();
    let (answer, ()) = tokio::join!(world.fetch(&mira, &issues), async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        world.disconnect(&mira, Service::Github).await;
    });
    answer.refused("denied");
    *world.net.slow_tokens.lock().unwrap() = None;
    world.drain().await;
    assert_eq!(world.net.octo.lock().unwrap().live(7), 0);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_late_revocation_spares_a_new_grant() {
    let Some((world, mira)) = world().await else {
        return;
    };
    let calendar = Service::GoogleCalendar;
    let live = || {
        world
            .net
            .google
            .lock()
            .unwrap()
            .live("calendar-client", GOOGLE)
    };
    world.connect(&mira, calendar, Access::Read, GOOGLE).await;
    world.disconnect(&mira, calendar).await;
    // Google would end this one too, because it is the same account.
    world.connect(&mira, calendar, Access::Read, GOOGLE).await;
    world.drain().await;
    assert!(live() > 0);
    assert_eq!(state(&world, &mira, calendar).await, State::Active);
    // The same if somebody else here uses the account.
    let theo = world.member("theo").await;
    world.connect(&theo, calendar, Access::Read, GOOGLE).await;
    world.disconnect(&theo, calendar).await;
    world.drain().await;
    assert!(live() > 0);
    world.disconnect(&mira, calendar).await;
    world.drain().await;
    assert_eq!(live(), 0);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_end_at_github_spares_a_connection_that_was_made_meanwhile() {
    let Some((world, mira)) = world().await else {
        return;
    };
    let github = Service::Github;
    let live = || world.net.octo.lock().unwrap().live(7);
    world.connect(&mira, github, Access::Write, MIRA).await;
    world.drain().await;
    // The end needs a new token first, and that takes long.
    world.advance(9 * HOUR);
    world.disconnect(&mira, github).await;
    let held = world.net.hold("/login/oauth/access_token", 0);
    let again = async {
        held.has_left().await;
        world.connect(&mira, github, Access::Write, MIRA).await;
        held.arrives();
    };
    tokio::join!(world.drain(), again);
    world.drain().await;
    // Only the old token ended.
    assert_eq!((live(), world.net.count("/grant?")), (1, 0));
    assert_eq!(state(&world, &mira, github).await, State::Active);

    // Now everything of the account ends, and the request is on its way.
    world.disconnect(&mira, github).await;
    let held = world.net.hold("/grant", 0);
    let again = async {
        held.has_left().await;
        let pending = world.pending(&mira, github, Access::Write, MIRA).await;
        world.activate(&mira, &pending).await.refused("unavailable");
        held.arrives();
        pending
    };
    let ((), pending) = tokio::join!(world.drain(), again);
    // What they agreed to meanwhile has ended with it, so nobody connects something dead.
    assert_eq!(live(), 0);
    world.activate(&mira, &pending).await.refused("invalid");
    world.connect(&mira, github, Access::Write, MIRA).await;
    world.drain().await;
    assert_eq!(live(), 1);
    assert_eq!(state(&world, &mira, github).await, State::Active);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limit_is_remembered_and_respected() {
    let Some((world, mira)) = world().await else {
        return;
    };
    world
        .connect(&mira, Service::Github, Access::Write, MIRA)
        .await;
    world.drain().await;
    let reset = world.server.now() / 1000 + 600;
    world.net.octo.lock().unwrap().left = Some((1, reset));
    world.fetch(&mira, &issues()).await.ok();
    let resting = world.connection(&mira, Service::Github).await;
    assert_eq!(resting.resting_until, Some(reset * 1000));
    let before = world.net.count("api.github.com");
    let answer = world.fetch(&mira, &issues()).await;
    answer.refused("rate_limited");
    assert_eq!(answer.body["retryAfterMs"], 600_000);
    world.command(&mira, &RefreshQueue {}).await.ok();
    world.drain().await;
    // Nobody ran into it again, neither the person nor a job.
    assert_eq!(world.net.count("api.github.com"), before);
    world.advance(600_000);
    world.fetch(&mira, &issues()).await.ok();

    // Without a time the pauses grow.
    let vague = || {
        Reply::new(
            403,
            json!({"message": "You have exceeded a secondary rate limit."}),
        )
    };
    let mut pauses = Vec::new();
    for _ in 0..3 {
        world.net.fail("/issues?", Fault::Instead(vague()));
        let answer = world.fetch(&mira, &issues()).await;
        answer.refused("rate_limited");
        let pause = answer.body["retryAfterMs"].as_i64().unwrap();
        pauses.push(pause);
        world.advance(pause);
    }
    assert!(pauses[0] >= MINUTE && pauses[1] >= 2 * MINUTE && pauses[2] >= 4 * MINUTE);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_members_use_connections_and_everyone_may_leave() {
    let Some((world, mira)) = world().await else {
        return;
    };
    let guest = world.session("guest").await;
    let answer = world.start(&guest, Service::Github, Access::Write).await;
    answer.refused("denied");
    world
        .connect(&mira, Service::Github, Access::Write, MIRA)
        .await;
    world.drain().await;
    // In a timeout one can read, and not take part.
    let until = world.server.now() + HOUR;
    world
        .sql(&format!("UPDATE members SET timeout_until = {until}"))
        .await;
    world.fetch(&mira, &issues()).await.ok();
    let answer = world
        .start(&mira, Service::GoogleCalendar, Access::Read)
        .await;
    answer.refused("denied");
    // Outside the workspace nothing reads with their account any more.
    world
        .sql("DELETE FROM members WHERE user_id = 'mira'")
        .await;
    world.fetch(&mira, &issues()).await.refused("denied");
    let before = world.net.count("api.github.com");
    world.advance(HOUR);
    world.drain().await;
    assert_eq!(world.net.count("api.github.com"), before);
    world.disconnect(&mira, Service::Github).await;
    world.drain().await;
    assert_eq!(world.net.octo.lock().unwrap().live(7), 0);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn endings_remove_grants() {
    let Some((world, mira)) = world().await else {
        return;
    };
    world
        .connect(&mira, Service::Github, Access::Write, MIRA)
        .await;
    world
        .connect(&mira, Service::GoogleDrive, Access::Write, GOOGLE)
        .await;
    let laptop = world.session("mira").await;
    world
        .pending(&laptop, Service::GoogleCalendar, Access::Read, GOOGLE)
        .await;
    let sign_out = world
        .post(&laptop, aulora_api::identity::path::SIGN_OUT, json!({}))
        .await;
    assert_eq!(sign_out.status, 200, "{sign_out:?}");
    assert_eq!(world.count("connection_visits").await, 0);
    world.drain().await;
    let live = |client| world.net.google.lock().unwrap().live(client, GOOGLE);
    assert_eq!(live("calendar-client"), 0);
    assert_eq!(live("drive-client"), 1);

    world.command(&mira, &DeleteAccount {}).await.ok();
    assert_eq!(world.count("connections").await, 0);
    world.drain().await;
    assert_eq!(live("drive-client"), 0);
    assert_eq!(world.net.octo.lock().unwrap().live(7), 0);
    world.server.close().await;
}

/// The shape that a pasted token of 1.x is imported in.
#[tokio::test(flavor = "multi_thread")]
async fn a_token_from_1x_asks_to_connect_again() {
    let Some((world, mira)) = world().await else {
        return;
    };
    let insert = "INSERT INTO connections (id, user_id, service, lost, created_at, updated_at)
        VALUES ('k17abc', 'mira', 'github', 'retired', 5, 5)";
    world.sql(insert).await;
    let old = world.connection(&mira, Service::Github).await;
    assert_eq!((old.state, old.lost), (State::Lost, Some(Lost::Retired)));
    assert_eq!((old.account, old.connected_at), (None, Some(5)));
    world.fetch(&mira, &issues()).await.refused("denied");
    world
        .connect(&mira, Service::Github, Access::Write, MIRA)
        .await;
    let new = world.connection(&mira, Service::Github).await;
    assert_eq!(new.state, State::Active);
    assert_eq!(new.id.unwrap().as_str(), "k17abc");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repeated_disconnect_does_not_end_a_later_connection() {
    let Some((world, mira)) = world().await else {
        return;
    };
    world
        .connect(&mira, Service::Github, Access::Write, MIRA)
        .await;
    let disconnect = Disconnect {
        service: Service::Github,
        reviewed: vec![],
    };
    let call = super::support::call("same-operation", world.server.now(), &disconnect);
    let call = json!(call);
    let path = aulora_api::COMMAND;
    world.post(&mira, path, call.clone()).await.ok();
    world
        .connect(&mira, Service::Github, Access::Write, MIRA)
        .await;
    // The reply was lost, and the client sends it again.
    world.post(&mira, path, call).await.ok();
    assert_eq!(state(&world, &mira, Service::Github).await, State::Active);
    world.advance(DAY);
    world.server.close().await;
}
