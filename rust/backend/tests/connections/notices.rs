//! What a connected account wakes someone for, and what it doesn't.
use super::world::{MINUTE, Person, SETTINGS, World};
use aulora_api::{
    access::Addon,
    connections::{Access, Service, State},
    github::{GetQueue, GetWaiting, Queue, Reason, Waiting},
    notifications::{
        GetPreferences, GetWake, NoticeKind, Preferences, REGISTER_DEVICE, SetConnections,
        SetReviews, Woken,
    },
};
use serde_json::json;

/// Mira works on `octo/app`, and has a phone.
async fn world() -> Option<(World, Person)> {
    let mut settings = SETTINGS.to_vec();
    settings.extend([
        ("PUSH_RELAY_URL", "http://127.0.0.1:8790"),
        ("PUSH_RELAY_TOKEN", "synthetic"),
    ]);
    let world = World::with(&settings).await?;
    {
        let mut octo = world.net.octo.lock().unwrap();
        octo.person(1, "mira");
        octo.person(2, "theo");
        octo.repo("octo/app", false, &[1, 2]);
        octo.open("octo/app", 2, true, 2, "A change");
        octo.open("octo/app", 3, true, 2, "Another change");
    }
    let mira = world.member("mira").await;
    let phone = json!({"platform": "ios", "target": {"type": "ios", "token": "ab".repeat(32)}});
    world.post(&mira, REGISTER_DEVICE, phone).await.ok();
    world
        .connect(&mira, Service::Github, Access::Write, "1")
        .await;
    world.drain().await;
    Some((world, mira))
}

impl World {
    /// How many wakes have left.
    async fn wakes(&self) -> i64 {
        self.count("wakes WHERE state = 'sent'").await
    }

    async fn woken(&self, person: &Person) -> Option<Woken> {
        self.query(person, &GetWake { wake: None }).await.read()
    }

    /// Who should review a change, and the next look at GitHub.
    async fn reviewers(&self, change: u64, people: serde_json::Value) {
        self.net
            .octo
            .lock()
            .unwrap()
            .change("octo/app", change, "requested_reviewers", people);
        self.advance(15 * MINUTE);
        self.drain().await;
    }

    /// Someone takes the grant away at GitHub, and the next look finds it out.
    async fn revoked(&self, person: &Person) {
        self.net.octo.lock().unwrap().revoke(1);
        self.advance(15 * MINUTE);
        self.drain().await;
        let connection = self.connection(person, Service::Github).await;
        assert_eq!(connection.state, State::Lost);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_review_that_waits_wakes_its_person_unless_they_said_no() {
    let Some((world, mira)) = world().await else {
        return;
    };
    let hers = || json!([{"id": 1, "login": "mira"}]);
    world.reviewers(2, hers()).await;
    assert_eq!(world.wakes().await, 1);
    let woken = world.woken(&mira).await.unwrap();
    assert_eq!((woken.kind, woken.channel), (NoticeKind::Review, None));
    let ask = GetWaiting {
        entry: woken.subject,
    };
    let found: Option<Waiting> = world.query(&mira, &ask).await.read();
    let found = found.unwrap();
    assert_eq!(found.reason, Reason::ReviewRequested);
    assert_eq!(found.item.title, "A change");
    // The whole queue names the same entry, so that a list can tell which one it is.
    let queue: Queue = world.query(&mira, &GetQueue {}).await.read();
    assert_eq!(queue.items, [found]);
    // The title is hers, and the notice has none.
    let theo = world.member("theo").await;
    let other: Option<Waiting> = world.query(&theo, &ask).await.read();
    assert_eq!(other, None);
    let told = "notices n WHERE to_jsonb(n)::text LIKE '%change%'";
    assert_eq!(world.count(told).await, 0);
    // Looking again isn't news.
    world.reviewers(2, hers()).await;
    assert_eq!(world.wakes().await, 1);

    let no = SetReviews { no_reviews: true };
    world.command(&mira, &no).await.ok();
    let own = GetPreferences { after: None };
    let own: Preferences = world.query(&mira, &own).await.read();
    assert!(own.no_reviews && !own.no_connections);
    world.reviewers(3, hers()).await;
    assert_eq!(world.wakes().await, 1);

    // Once it is done, there is nothing to open any more.
    world.reviewers(2, json!([])).await;
    assert_eq!(world.woken(&mira).await, None);
    let found: Option<Waiting> = world.query(&mira, &ask).await.read();
    assert_eq!(found, None);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_connection_wakes_its_person_unless_they_said_no() {
    let Some((world, mira)) = world().await else {
        return;
    };
    let connection = world.connection(&mira, Service::Github).await.id;
    world.revoked(&mira).await;
    assert_eq!(world.wakes().await, 1);
    let woken = world.woken(&mira).await.unwrap();
    assert_eq!(woken.kind, NoticeKind::Connection);
    assert_eq!(Some(woken.subject), connection);
    // Nobody asks GitHub again, so it is said once.
    world.advance(15 * MINUTE);
    world.drain().await;
    assert_eq!(world.wakes().await, 1);

    world
        .connect(&mira, Service::Github, Access::Write, "1")
        .await;
    world.drain().await;
    assert_eq!(world.woken(&mira).await, None);
    // Nobody can connect an account while the workspace has the service switched off.
    world.revoked(&mira).await;
    assert_eq!(world.wakes().await, 2);
    assert!(world.woken(&mira).await.is_some());
    world.switch(&mira, Addon::Github, false).await;
    assert_eq!(world.woken(&mira).await, None);
    world.switch(&mira, Addon::Github, true).await;
    assert!(world.woken(&mira).await.is_some());
    world
        .connect(&mira, Service::Github, Access::Write, "1")
        .await;
    world.drain().await;
    let no = SetConnections {
        no_connections: true,
    };
    world.command(&mira, &no).await.ok();
    world.revoked(&mira).await;
    assert_eq!(world.wakes().await, 2);
    world.server.close().await;
}
