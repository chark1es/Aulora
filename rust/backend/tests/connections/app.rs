//! The GitHub App that an owner registers with two buttons, and what owners
//! hear about the settings.
use super::world::{HOUR, Person, SETTINGS, TX, World, parts};
use aulora_api::{
    connections::{
        Access, GetSetup, RemoveGithubApp, Service, Setup, SetupLevel, Source, State, path,
    },
    github::{InstallationPage, Installations},
};
use ring::hmac;
use serde_json::{Value, json};

/// Without any setting for GitHub.
async fn world() -> Option<(World, Person)> {
    let world = World::with(&SETTINGS[4..6]).await?;
    world.net.octo.lock().unwrap().person(1, "mira");
    let mira = world.member("mira").await;
    world
        .sql("UPDATE members SET owner = true WHERE user_id = 'mira'")
        .await;
    Some((world, mira))
}

async fn start(world: &World, person: &Person, organization: Option<&str>) -> super::world::Answer {
    let body = json!({"organization": organization, "returnTo": "app", "tx": TX});
    world.post(person, path::GITHUB_APP_START, body).await
}

/// Up to GitHub's page: the browser's cookie and the server's form.
async fn form(world: &World, person: &Person) -> (String, String) {
    let started = start(world, person, None).await.ok();
    let page = world.go(started.body["url"].as_str().unwrap()).await.ok();
    let cookie = page.cookie.unwrap();
    (cookie.split(';').next().unwrap().to_owned(), page.text)
}

async fn back(world: &World, cookie: &str, query: &str) -> Value {
    let url = world.url(&format!("/oauth/github/app?{query}"));
    let request = world.http.get(url).header("cookie", cookie);
    let answer = world.send(request).await;
    assert_eq!(answer.status, 303, "{answer:?}");
    json!(parts(&answer.location.unwrap()))
}

async fn register(world: &World, owner: &Person) {
    let (cookie, form) = form(world, owner).await;
    let (query, _) = world.net.octo.lock().unwrap().register(&form);
    let back = back(world, &cookie, &query).await;
    assert_eq!(
        (&back["done"], &back["tx"]),
        (&json!("github-app"), &json!(TX))
    );
}

async fn github(world: &World, owner: &Person) -> Setup {
    let list: Vec<Setup> = world.query(owner, &GetSetup {}).await.read();
    let mut list = list.into_iter();
    list.find(|one| one.service == Service::Github).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_owner_registers_an_app_and_people_connect() {
    let Some((world, mira)) = world().await else {
        return;
    };
    let before = github(&world, &mira).await;
    assert_eq!((before.level, before.source), (SetupLevel::Off, None));
    assert_eq!(before.missing.len(), 2);
    assert_eq!(before.callback, "https://team.example/oauth/github");

    let (cookie, form) = form(&world, &mira).await;
    let (query, manifest) = world.net.octo.lock().unwrap().register(&form);
    let callback = "https://team.example/oauth/github";
    assert_eq!(manifest["callback_urls"], json!([callback]));
    // The wrong browser doesn't spoil it, and the way works once.
    let stranger = back(&world, "a=b", &query).await;
    assert_eq!(stranger["error"], "state_mismatch");
    assert_eq!(back(&world, &cookie, &query).await["done"], "github-app");
    assert_eq!(
        back(&world, &cookie, &query).await["error"],
        "state_mismatch"
    );

    let after = github(&world, &mira).await;
    assert_eq!(after.level, SetupLevel::Ready);
    assert_eq!(after.source, Some(Source::Registered));
    let manage = after.manage_url.as_deref();
    assert_eq!(manage, Some("https://github.com/apps/aulora-team"));
    for secret in ["made-by-github", "hook-by-github", "a-private-key"] {
        let sql = format!("connection_apps a WHERE to_jsonb(a)::text LIKE '%{secret}%'");
        assert_eq!(world.count(&sql).await, 0, "{secret}");
        assert!(!json!(after).to_string().contains(secret));
    }

    // Everything works with it: connecting, installing and webhooks.
    let service = Service::Github;
    world.connect(&mira, service, Access::Write, "1").await;
    let page: InstallationPage = world.fetch(&mira, &Installations { page: 1 }).await.read();
    let install = "https://github.com/apps/aulora-team/installations/new";
    assert_eq!(page.install_url.as_deref(), Some(install));
    let key = hmac::Key::new(hmac::HMAC_SHA256, b"hook-by-github");
    let tag = hmac::sign(&key, b"{}");
    let tag: String = tag.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    let request = world
        .http
        .post(world.url("/v2/github/webhook"))
        .header("x-github-event", "issues")
        .header("x-github-delivery", "d-1")
        .header("x-hub-signature-256", format!("sha256={tag}"))
        .body("{}");
    assert_eq!(world.send(request).await.status, 204);
    start(&world, &mira, None).await.refused("conflict");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_grant_of_the_old_app_ends_with_the_next_one() {
    let Some((world, mira)) = world().await else {
        return;
    };
    register(&world, &mira).await;
    let service = Service::Github;
    world.connect(&mira, service, Access::Write, "1").await;
    world.command(&mira, &RemoveGithubApp {}).await.ok();
    let state = async || world.connection(&mira, service).await.state;
    assert_eq!(state().await, State::Unavailable);
    world
        .command(&mira, &RemoveGithubApp {})
        .await
        .refused("not_found");
    register(&world, &mira).await;
    let installations = Installations { page: 1 };
    world.fetch(&mira, &installations).await.refused("denied");
    assert_eq!(state().await, State::Lost);
    world.connect(&mira, service, Access::Write, "1").await;
    world.fetch(&mira, &installations).await.ok();
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_an_owner_who_just_confirmed_registers_one() {
    let Some((world, mira)) = world().await else {
        return;
    };
    let theo = world.member("theo").await;
    start(&world, &theo, None).await.refused("denied");
    world.query(&theo, &GetSetup {}).await.refused("denied");
    world
        .command(&theo, &RemoveGithubApp {})
        .await
        .refused("denied");
    start(&world, &mira, Some("a/b")).await.refused("invalid");

    // Whoever isn't an owner any more at the end gets nothing.
    let (cookie, page) = form(&world, &mira).await;
    let (query, _) = world.net.octo.lock().unwrap().register(&page);
    world.sql("UPDATE members SET owner = false").await;
    assert_eq!(back(&world, &cookie, &query).await["error"], "auth_failed");
    world
        .sql("UPDATE members SET owner = true WHERE user_id = 'mira'")
        .await;
    // The same after an hour, or if the owner changed their mind.
    let (cookie, page) = form(&world, &mira).await;
    let (query, _) = world.net.octo.lock().unwrap().register(&page);
    let (other, page) = form(&world, &mira).await;
    let (_, rest) = page.split_once("?state=").unwrap();
    let cancelled = format!("state={}", rest.split('"').next().unwrap());
    let end = back(&world, &other, &cancelled).await;
    assert_eq!(end["error"], "auth_cancelled");
    world.advance(HOUR);
    assert_eq!(back(&world, &cookie, &query).await["error"], "auth_expired");
    assert_eq!(world.count("connection_apps").await, 0);
    start(&world, &mira, None).await.refused("confirm_required");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_deployment_has_the_last_word() {
    let Some(world) = World::with(&SETTINGS[..5]).await else {
        return;
    };
    let mira = world.member("mira").await;
    world.sql("UPDATE members SET owner = true").await;
    let setup = github(&world, &mira).await;
    assert_eq!(setup.source, Some(Source::Deployment));
    assert_eq!(setup.level, SetupLevel::Ready);
    start(&world, &mira, None).await.refused("conflict");
    let list: Vec<Setup> = world.query(&mira, &GetSetup {}).await.read();
    let calendar = list
        .iter()
        .find(|one| one.service == Service::GoogleCalendar)
        .unwrap();
    assert_eq!(calendar.level, SetupLevel::Incomplete);
    assert_eq!(calendar.missing, ["GOOGLE_CALENDAR_CLIENT_SECRET"]);
    world.server.close().await;
}
