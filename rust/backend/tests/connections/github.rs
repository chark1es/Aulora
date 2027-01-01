use super::{
    net::{Answer as Reply, Fault},
    world::{DAY, HOOK, HOUR, MINUTE, Person, World},
};
use aulora_api::{
    access::Addon,
    connections::{Access, Service, State},
    github::*,
};
use aulora_backend::run_next;
use ring::hmac;
use serde_json::{Value, json};

/// Mira and Theo work on `octo/app`. Only Mira sees `octo/secret`.
async fn world() -> Option<(World, Person, Person)> {
    let world = World::new().await?;
    {
        let mut octo = world.net.octo.lock().unwrap();
        octo.person(1, "mira");
        octo.person(2, "theo");
        octo.repo("octo/app", false, &[1, 2]);
        octo.repo("octo/secret", true, &[1]);
        octo.open("octo/app", 1, false, 2, "An issue");
        octo.open("octo/app", 2, true, 2, "A change");
        octo.open("octo/secret", 3, false, 1, "The secret plan");
    }
    let (mira, theo) = (world.member("mira").await, world.member("theo").await);
    world
        .connect(&mira, Service::Github, Access::Write, "1")
        .await;
    world
        .connect(&theo, Service::Github, Access::Write, "2")
        .await;
    world.drain().await;
    Some((world, mira, theo))
}

fn items(repository: &str, kind: Kind) -> Items {
    Items {
        repository: repository.into(),
        kind,
        filter: Filter::Open,
        page: 1,
    }
}

async fn queue(world: &World, person: &Person) -> Queue {
    world.query(person, &GetQueue {}).await.read()
}

fn titles(queue: &Queue) -> Vec<(Reason, &str)> {
    let items = queue.items.iter();
    items
        .map(|one| (one.reason, one.item.title.as_str()))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn someone_browses_with_their_own_eyes() {
    let Some((world, mira, theo)) = world().await else {
        return;
    };
    let page: InstallationPage = world.fetch(&mira, &Installations { page: 1 }).await.read();
    assert_eq!(
        (page.items[0].id, page.items[0].account.as_str()),
        (1, "octo")
    );
    let install = page.install_url.unwrap();
    assert_eq!(
        install,
        "https://github.com/apps/team-app/installations/new"
    );
    let list = Repositories {
        installation: 1,
        page: 1,
    };
    let names = |page: Page<Repository>| -> Vec<String> {
        page.items.into_iter().map(|one| one.name).collect()
    };
    let hers: Page<Repository> = world.fetch(&mira, &list).await.read();
    assert!(hers.items.iter().any(|one| one.private));
    assert_eq!(names(hers), ["octo/app", "octo/secret"]);
    assert_eq!(names(world.fetch(&theo, &list).await.read()), ["octo/app"]);

    // GitHub's issues have pull requests among them. Ours don't.
    let issues: Page<Item> = world
        .fetch(&mira, &items("octo/app", Kind::Issue))
        .await
        .read();
    assert_eq!(issues.items.len(), 1);
    let issue = &issues.items[0];
    assert_eq!((issue.number, issue.state), (1, ItemState::Open));
    // Not the address that the answer had.
    assert_eq!(issue.url, "https://github.com/octo/app/issues/1");
    assert_eq!(issue.labels, ["bug"]);
    let pulls: Page<Item> = world
        .fetch(&mira, &items("octo/app", Kind::Pull))
        .await
        .read();
    assert_eq!(pulls.items[0].url, "https://github.com/octo/app/pull/2");

    let secret = items("octo/secret", Kind::Issue);
    world.fetch(&mira, &secret).await.ok();
    // Also after Mira's answer was kept.
    world.fetch(&theo, &secret).await.refused("not_found");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn details_changes_and_reviews_are_read() {
    let Some((world, mira, _)) = world().await else {
        return;
    };
    let get = |kind, number| GetItem {
        repository: "octo/app".into(),
        kind,
        number,
    };
    let detail: Detail = world.fetch(&mira, &get(Kind::Pull, 2)).await.read();
    let pull = detail.pull.unwrap();
    assert_eq!((pull.head.as_str(), pull.mergeable), ("octo:work", None));
    let detail: Detail = world.fetch(&mira, &get(Kind::Issue, 1)).await.read();
    assert_eq!((detail.body.as_str(), detail.pull), ("Text", None));
    world
        .fetch(&mira, &get(Kind::Issue, 2))
        .await
        .refused("not_found");
    let (repository, number, page) = ("octo/app".to_owned(), 2, 1);
    let files = Files {
        repository: repository.clone(),
        number,
        page,
    };
    let files: Page<File> = world.fetch(&mira, &files).await.read();
    assert!(files.items[0].patch.is_some() && files.items[1].patch.is_none());
    let reviews = Reviews {
        repository: repository.clone(),
        number,
        page,
    };
    let reviews: Page<Review> = world.fetch(&mira, &reviews).await.read();
    assert_eq!(reviews.items[0].state, "APPROVED");
    let comments = ReviewComments {
        repository,
        number,
        page,
    };
    let comments: Page<ReviewComment> = world.fetch(&mira, &comments).await.read();
    // A deleted account and a line that is gone.
    assert_eq!(
        (&comments.items[0].author, comments.items[0].line),
        (&None, None)
    );
    // Merged is its own state.
    {
        let mut octo = world.net.octo.lock().unwrap();
        octo.change("octo/app", 2, "state", "closed".into());
        octo.change("octo/app", 2, "merged_at", "2027-01-11T08:00:00Z".into());
    }
    let detail: Detail = world.fetch(&mira, &get(Kind::Pull, 2)).await.read();
    assert_eq!(detail.item.state, ItemState::Merged);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn names_and_pages_are_checked_before_anything_is_sent() {
    let Some((world, mira, _)) = world().await else {
        return;
    };
    let before = world.net.count("api.github.com");
    for name in [
        "octo",
        "octo/..",
        "octo/app/x",
        "../user",
        "octo/a?b",
        "octo/a b",
    ] {
        let answer = world.fetch(&mira, &items(name, Kind::Issue)).await;
        answer.refused("invalid");
    }
    for page in [0, 1001] {
        let list = Items {
            page,
            ..items("octo/app", Kind::Issue)
        };
        world.fetch(&mira, &list).await.refused("invalid");
    }
    assert_eq!(world.net.count("api.github.com"), before);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_follow_and_a_new_name_is_found() {
    let Some((world, mira, _)) = world().await else {
        return;
    };
    {
        let mut octo = world.net.octo.lock().unwrap();
        octo.page = Some(1);
        octo.open("octo/app", 4, false, 2, "Another issue");
        octo.renamed.insert("octo/old".into(), "octo/app".into());
    }
    let mut seen = Vec::new();
    for page in 1..10 {
        let list = Items {
            page,
            ..items("octo/app", Kind::Issue)
        };
        let answer: Page<Item> = world.fetch(&mira, &list).await.read();
        seen.extend(answer.items.into_iter().map(|item| item.number));
        if !answer.more {
            break;
        }
    }
    assert_eq!(seen, [1, 4]);
    let get = GetItem {
        repository: "octo/old".into(),
        kind: Kind::Issue,
        number: 1,
    };
    let detail: Detail = world.fetch(&mira, &get).await.read();
    assert_eq!(detail.item.title, "An issue");
    // The token goes to GitHub's API and nowhere else.
    let away = Reply::new(301, Value::Null).with("location", "https://evil.example/repos");
    world
        .net
        .fail("/repos/octo/app/issues/1", Fault::Instead(away));
    let get = GetItem {
        repository: "octo/app".into(),
        ..get
    };
    world.fetch(&mira, &get).await.refused("not_found");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unchanged_answer_costs_nothing_and_still_needs_access() {
    let Some((world, mira, _)) = world().await else {
        return;
    };
    let secret = items("octo/secret", Kind::Issue);
    let first: Page<Item> = world.fetch(&mira, &secret).await.read();
    let reset = world.server.now() / 1000 + 600;
    world.net.octo.lock().unwrap().left = Some((5, reset));
    let second: Page<Item> = world.fetch(&mira, &secret).await.read();
    assert_eq!(first, second);
    // The fake counts only what isn't 304.
    assert_eq!(world.net.octo.lock().unwrap().left, Some((5, reset)));
    {
        let mut octo = world.net.octo.lock().unwrap();
        octo.change("octo/secret", 3, "title", "Another plan".into());
    }
    let third: Page<Item> = world.fetch(&mira, &secret).await.read();
    assert_eq!(third.items[0].title, "Another plan");
    // What was kept doesn't outlive the access to the repository.
    {
        let mut octo = world.net.octo.lock().unwrap();
        octo.repos.get_mut("octo/secret").unwrap().people.clear();
    }
    world.fetch(&mira, &secret).await.refused("not_found");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_shows_everyone_only_what_they_may_see() {
    let Some((world, mira, theo)) = world().await else {
        return;
    };
    let secret = "https://github.com/octo/secret/issues/3";
    let preview: Preview = world
        .fetch(&mira, &GetPreview { url: secret.into() })
        .await
        .read();
    assert!(preview.private);
    assert_eq!(preview.shared.title, "The secret plan");
    assert_eq!(preview.shared.state, Some(ItemState::Open));
    let answer = world.fetch(&theo, &GetPreview { url: secret.into() }).await;
    answer.refused("not_found");
    let open = "https://github.com/octo/app";
    let resolve = Resolve {
        urls: vec![secret.into(), open.into(), "https://example.com/x".into()],
    };
    let shown = |list: Vec<Resolved>| -> Vec<Option<String>> {
        let now = list.into_iter().map(|one| one.now);
        now.map(|now| now.map(|shared| shared.title)).collect()
    };
    let hers = shown(world.fetch(&mira, &resolve).await.read());
    let app = Some("octo/app".to_owned());
    assert_eq!(hers, [Some("The secret plan".into()), app.clone(), None]);
    let his = shown(world.fetch(&theo, &resolve).await.read());
    assert_eq!(his, [None, app, None]);
    let many = Resolve {
        urls: vec![open.into(); MAX_LINKS + 1],
    };
    world.fetch(&mira, &many).await.refused("invalid");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_queue_has_what_waits_for_each_person() {
    let Some((world, mira, theo)) = world().await else {
        return;
    };
    assert!(queue(&world, &mira).await.items.is_empty());
    {
        let mut octo = world.net.octo.lock().unwrap();
        let hers = json!([{"id": 1, "login": "mira"}]);
        octo.change("octo/app", 2, "requested_reviewers", hers.clone());
        octo.change("octo/secret", 3, "assignees", hers);
        octo.change("octo/app", 2, "test_changes", true.into());
    }
    world.advance(15 * MINUTE);
    world.drain().await;
    let hers = queue(&world, &mira).await;
    assert_eq!(
        titles(&hers),
        [
            (Reason::ReviewRequested, "A change"),
            (Reason::Assigned, "The secret plan")
        ]
    );
    assert_eq!(hers.synced_at, Some(world.server.now()));
    let his = queue(&world, &theo).await;
    assert_eq!(titles(&his), [(Reason::ChangesRequested, "A change")]);
    let guest = world.session("guest").await;
    world.query(&guest, &GetQueue {}).await.refused("denied");

    // GitHub gave up early, so what is missing may still be there.
    {
        let mut octo = world.net.octo.lock().unwrap();
        octo.change("octo/app", 2, "requested_reviewers", json!([]));
        octo.incomplete = true;
    }
    world.command(&mira, &RefreshQueue {}).await.ok();
    world.drain().await;
    assert_eq!(queue(&world, &mira).await.items.len(), 2);
    world.net.octo.lock().unwrap().incomplete = false;
    world.command(&mira, &RefreshQueue {}).await.ok();
    world.drain().await;
    assert_eq!(queue(&world, &mira).await.items.len(), 1);
    world.server.close().await;
}

/// The first search takes GitHub too long, and it gives only a part. The rest isn't new.
#[tokio::test(flavor = "multi_thread")]
async fn a_first_answer_that_is_only_a_part_makes_no_old_request_new() {
    let Some((world, _, _)) = world().await else {
        return;
    };
    let hers = json!([{"id": 3, "login": "nora"}]);
    let incomplete = |is_so: bool| world.net.octo.lock().unwrap().incomplete = is_so;
    let ask = |number: u64| {
        let mut octo = world.net.octo.lock().unwrap();
        octo.open("octo/app", number, true, 2, "An old change");
        octo.change("octo/app", number, "requested_reviewers", hers.clone());
    };
    {
        let mut octo = world.net.octo.lock().unwrap();
        octo.person(3, "nora");
        octo.repos.get_mut("octo/app").unwrap().people.push(3);
    }
    let nora = world.member("nora").await;
    ask(41);
    incomplete(true);
    let heard = async || {
        let events = "stream_events WHERE stream = 'user:nora' AND kind = 'github.queue'";
        world.count(events).await
    };
    world
        .connect(&nora, Service::Github, Access::Write, "3")
        .await;
    world.drain().await;
    // What is there is shown, and nobody says that it is everything.
    let part = queue(&world, &nora).await;
    assert_eq!((part.items.len(), part.synced_at), (1, None));
    ask(42);
    world.advance(15 * MINUTE);
    world.drain().await;
    let part = queue(&world, &nora).await;
    assert_eq!((part.items.len(), part.synced_at), (2, None));

    // Nothing else has changed, and the apps hear of it all the same.
    incomplete(false);
    let before = heard().await;
    world.advance(15 * MINUTE);
    world.drain().await;
    let whole = queue(&world, &nora).await;
    assert_eq!(whole.items.len(), 2);
    assert_eq!(whole.synced_at, Some(world.server.now()));
    assert_eq!(heard().await, before + 1);
    let told = "for_you WHERE user_id = 'nora'";
    assert_eq!(world.count(told).await, 0);

    // From now on a part is enough to know a new one by.
    incomplete(true);
    ask(43);
    world.advance(15 * MINUTE);
    world.drain().await;
    let after = queue(&world, &nora).await;
    assert_eq!(after.items.len(), 3);
    assert_eq!(after.synced_at, Some(world.server.now()));
    assert_eq!(world.count(told).await, 1);
    world.server.close().await;
}

/// GitHub gives a hundred at a time. Here it gives one.
#[tokio::test(flavor = "multi_thread")]
async fn a_long_queue_is_read_to_its_end() {
    let Some((world, mira, _)) = world().await else {
        return;
    };
    let hers = json!([{"id": 1, "login": "mira"}]);
    {
        let mut octo = world.net.octo.lock().unwrap();
        for number in 31..34 {
            octo.open("octo/app", number, true, 2, "Another change");
            octo.change("octo/app", number, "requested_reviewers", hers.clone());
        }
        octo.page = Some(1);
    }
    world.advance(15 * MINUTE);
    world.drain().await;
    let entries = "github_queue WHERE reason = 'review'";
    assert_eq!(world.count(entries).await, 3);
    let ids = async || -> Vec<String> {
        let sql = "SELECT id FROM github_queue ORDER BY id";
        let all = sqlx::query_scalar(sql).fetch_all(world.server.state.pool());
        all.await.unwrap()
    };
    let before = ids().await;
    // One more comes in front, and the others keep their names, so nobody hears of them again.
    {
        let mut octo = world.net.octo.lock().unwrap();
        octo.open("octo/app", 30, true, 2, "The first");
        octo.change("octo/app", 30, "requested_reviewers", hers);
    }
    world.command(&mira, &RefreshQueue {}).await.ok();
    world.drain().await;
    let after = ids().await;
    assert_eq!(after.len(), 4);
    assert!(before.iter().all(|id| after.contains(id)));
    // One that is over goes, because all of them were read.
    {
        let mut octo = world.net.octo.lock().unwrap();
        octo.change("octo/app", 33, "requested_reviewers", json!([]));
    }
    world.command(&mira, &RefreshQueue {}).await.ok();
    world.drain().await;
    assert_eq!(world.count(entries).await, 3);
    world.server.close().await;
}

pub struct Hook<'a> {
    pub event: &'a str,
    pub delivery: &'a str,
    pub key: &'a str,
}

pub async fn deliver(world: &World, hook: &Hook<'_>, body: &Value) -> u16 {
    let body = body.to_string();
    let key = hmac::Key::new(hmac::HMAC_SHA256, hook.key.as_bytes());
    let tag = hmac::sign(&key, body.as_bytes());
    let tag: String = tag.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    let request = world
        .http
        .post(world.url("/v2/github/webhook"))
        .header("x-github-event", hook.event)
        .header("x-github-delivery", hook.delivery)
        .header("x-hub-signature-256", format!("sha256={tag}"))
        .body(body);
    world.send(request).await.status
}

#[tokio::test(flavor = "multi_thread")]
async fn a_webhook_only_says_where_to_look() {
    let Some((world, mira, _)) = world().await else {
        return;
    };
    let hers = json!([{"id": 1, "login": "mira"}]);
    {
        let mut octo = world.net.octo.lock().unwrap();
        octo.change("octo/app", 2, "requested_reviewers", hers);
    }
    let body = json!({
        "action": "review_requested", "requested_reviewer": {"id": 1}, "sender": {"id": 2},
        "repository": {"full_name": "octo/app"},
        "pull_request": {"title": "A lie", "number": 99},
    });
    let hook = |delivery, key| Hook {
        event: "pull_request",
        delivery,
        key,
    };
    let searches = |world: &World| world.net.count("/search/issues");
    let before = searches(&world);
    assert_eq!(deliver(&world, &hook("d-1", "guess"), &body).await, 403);
    world.advance(5000);
    world.drain().await;
    assert_eq!(searches(&world), before);
    assert_eq!(deliver(&world, &hook("d-1", HOOK), &body).await, 204);
    world.advance(5000);
    world.drain().await;
    // What GitHub says counts, and not what the message said.
    let after = queue(&world, &mira).await;
    assert_eq!(titles(&after), [(Reason::ReviewRequested, "A change")]);
    // Mira and Theo, four searches each.
    assert_eq!(searches(&world), before + 8);
    // The same delivery again does nothing.
    assert_eq!(deliver(&world, &hook("d-1", HOOK), &body).await, 204);
    world.advance(5000);
    world.drain().await;
    assert_eq!(searches(&world), before + 8);
    // Many at once cost one read.
    for delivery in ["d-2", "d-3", "d-4"] {
        assert_eq!(deliver(&world, &hook(delivery, HOOK), &body).await, 204);
    }
    world.advance(5000);
    world.drain().await;
    assert_eq!(searches(&world), before + 16);
    let other = Hook {
        event: "star",
        delivery: "d-5",
        key: HOOK,
    };
    assert_eq!(deliver(&world, &other, &body).await, 204);
    assert_eq!(world.count("github_deliveries").await, 4);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_late_word_of_a_revocation_does_not_end_a_new_grant() {
    let Some((world, mira, _)) = world().await else {
        return;
    };
    let hook = |delivery| Hook {
        event: "github_app_authorization",
        delivery,
        key: HOOK,
    };
    let body = json!({"action": "revoked", "sender": {"id": 1}});
    // It belongs to a grant that was replaced long ago.
    assert_eq!(deliver(&world, &hook("d-1"), &body).await, 204);
    world.drain().await;
    let state = async || world.connection(&mira, Service::Github).await.state;
    assert_eq!(state().await, State::Active);
    world.net.octo.lock().unwrap().revoke(1);
    assert_eq!(deliver(&world, &hook("d-2"), &body).await, 204);
    world.drain().await;
    assert_eq!(state().await, State::Lost);
    world.server.close().await;
}

async fn comment(world: &World, person: &Person, body: &str) -> aulora_api::Id {
    let own = world.connection(person, Service::Github).await.account;
    let command = SendComment {
        account: own.unwrap().id,
        repository: "octo/app".into(),
        number: 1,
        body: body.into(),
    };
    world.command(person, &command).await.read()
}

async fn sent(world: &World, person: &Person, id: &aulora_api::Id) -> Sent {
    world
        .query(person, &GetSent { id: id.clone() })
        .await
        .read()
}

fn on_issue(world: &World) -> Vec<String> {
    let octo = world.net.octo.lock().unwrap();
    let rows = octo.repos["octo/app"].comments.iter();
    rows.map(|(_, row)| row["body"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_comment_arrives_once_whatever_gets_lost() {
    let Some((world, mira, theo)) = world().await else {
        return;
    };
    let id = comment(&world, &mira, " Looks good ").await;
    assert_eq!(sent(&world, &mira, &id).await, Sent::Sending);
    // Two workers, one comment.
    let state = &world.server.state;
    let (one, two) = tokio::join!(run_next(state), run_next(state));
    assert!(one.unwrap() || two.unwrap());
    world.drain().await;
    assert_eq!(on_issue(&world), ["Looks good"]);
    let Sent::Sent { url } = sent(&world, &mira, &id).await else {
        panic!("not sent");
    };
    assert!(url.starts_with("https://github.com/octo/app/issues/1#"));
    world
        .query(&theo, &GetSent { id })
        .await
        .refused("not_found");

    // The request itself gets lost, so the next try looks before it sends. The equal
    // comment from before isn't taken for this one.
    world.net.fail(
        "POST api.github.com/repos/octo/app/issues/1/comments",
        Fault::Lost,
    );
    let id = comment(&world, &mira, "Looks good").await;
    world.drain().await;
    assert_eq!(sent(&world, &mira, &id).await, Sent::Sending);
    world.advance(MINUTE);
    world.drain().await;
    assert!(matches!(sent(&world, &mira, &id).await, Sent::Sent { .. }));
    assert_eq!(on_issue(&world), ["Looks good", "Looks good"]);
    let left: i64 = world
        .count("github_comments WHERE letter IS NOT NULL")
        .await;
    assert_eq!(left, 0);
    world.server.close().await;
}

/// GitHub has no key, so a comment that is there can be the lost one or another one.
#[tokio::test(flavor = "multi_thread")]
async fn nobody_guesses_whether_a_comment_arrived() {
    const POST: &str = "POST api.github.com/repos/octo/app/issues/1/comments";
    let Some((world, mira, _)) = world().await else {
        return;
    };
    let settle = async |id| {
        world.drain().await;
        assert_eq!(sent(&world, &mira, &id).await, Sent::Sending);
        world.advance(MINUTE);
        world.drain().await;
        sent(&world, &mira, &id).await
    };
    // It arrived, and only the answer got lost.
    world.net.fail(POST, Fault::AnswerLost);
    let id = comment(&world, &mira, "Looks good").await;
    assert_eq!(settle(id).await, Sent::Unsure);
    assert_eq!(on_issue(&world), ["Looks good"]);

    // It never arrived, but Mira wrote the same words on GitHub meanwhile.
    world.advance(HOUR);
    world.net.fail(POST, Fault::Lost);
    let id = comment(&world, &mira, "Ship it").await;
    world.drain().await;
    let at = jiff::Timestamp::from_millisecond(world.server.now()).unwrap();
    let own = |id: u64, user: u64, body: &str| {
        let row = json!({
            "id": id, "body": body, "user": {"id": user, "login": "someone"},
            "created_at": at.to_string(), "updated_at": at.to_string(),
            "html_url": format!("https://github.com/octo/app/issues/1#issuecomment-{id}"),
        });
        let mut octo = world.net.octo.lock().unwrap();
        let repo = octo.repos.get_mut("octo/app").unwrap();
        repo.comments.push((1, row));
    };
    own(900, 1, "Ship it");
    assert_eq!(settle(id).await, Sent::Unsure);
    assert_eq!(on_issue(&world), ["Looks good", "Ship it"]);

    // What others write says nothing about it.
    world.advance(HOUR);
    world.net.fail(POST, Fault::Lost);
    let id = comment(&world, &mira, "Done").await;
    world.drain().await;
    own(901, 2, "Done");
    assert!(matches!(settle(id).await, Sent::Sent { .. }));
    assert_eq!(on_issue(&world).len(), 4);

    // Nobody can look any more, so nobody says that it wasn't sent.
    world.advance(HOUR);
    world.net.fail(POST, Fault::AnswerLost);
    let id = comment(&world, &mira, "Late").await;
    world.drain().await;
    world.net.octo.lock().unwrap().repos.remove("octo/app");
    assert_eq!(settle(id).await, Sent::Unsure);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_comment_says_why_and_a_disconnect_stops_it() {
    let Some((world, mira, theo)) = world().await else {
        return;
    };
    let command = SendComment {
        account: "2".into(),
        repository: "octo/secret".into(),
        number: 3,
        body: "Hello".into(),
    };
    let id = world.command(&theo, &command).await.read();
    world.drain().await;
    let failed = sent(&world, &theo, &id).await;
    assert!(matches!(failed, Sent::Failed { .. }), "{failed:?}");
    for body in ["", "  ", &"x".repeat(65_537)] {
        let command = SendComment {
            account: "1".into(),
            body: body.into(),
            repository: "octo/app".into(),
            number: 1,
        };
        world.command(&mira, &command).await.refused("invalid");
    }
    let id = comment(&world, &mira, "Too late").await;
    world.disconnect(&mira, Service::Github).await;
    world.drain().await;
    assert!(on_issue(&world).is_empty());
    world
        .query(&mira, &GetSent { id })
        .await
        .refused("not_found");
    // In a timeout nobody speaks through Aulora.
    let until = world.server.now() + MINUTE;
    world
        .sql(&format!("UPDATE members SET timeout_until = {until}"))
        .await;
    let command = SendComment {
        account: "2".into(),
        repository: "octo/app".into(),
        number: 1,
        body: "Hello".into(),
    };
    world.command(&theo, &command).await.refused("denied");
    world.server.close().await;
}

/// It was written without a connection, and meanwhile another device has changed the account.
#[tokio::test(flavor = "multi_thread")]
async fn a_comment_never_goes_out_with_another_account() {
    let Some((world, mira, _)) = world().await else {
        return;
    };
    let command = |account: &str| SendComment {
        account: account.into(),
        repository: "octo/app".into(),
        number: 1,
        body: "From work".into(),
    };
    {
        // The other account may comment there too, so only Aulora stops it.
        let mut octo = world.net.octo.lock().unwrap();
        octo.person(4, "mira-at-home");
        let repo = octo.repos.get_mut("octo/app").unwrap();
        repo.people.push(4);
    }
    world.disconnect(&mira, Service::Github).await;
    world
        .connect(&mira, Service::Github, Access::Write, "4")
        .await;
    let other = world.command(&mira, &command("1")).await;
    other.refused("invalid");
    world.drain().await;
    assert!(on_issue(&world).is_empty());
    // Whoever has looked at it sends it with the new one.
    world.command(&mira, &command("4")).await.ok();
    world.drain().await;
    assert_eq!(on_issue(&world), ["From work"]);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn turned_off_github_waits_and_loses_nothing() {
    let Some((world, mira, theo)) = world().await else {
        return;
    };
    let review = |people: Value| {
        let mut octo = world.net.octo.lock().unwrap();
        octo.change("octo/app", 2, "requested_reviewers", people);
    };
    review(json!([{"id": 1, "login": "mira"}]));
    world.command(&mira, &RefreshQueue {}).await.ok();
    world.drain().await;
    assert_eq!(queue(&world, &mira).await.items.len(), 1);
    let id = comment(&world, &mira, "Later").await;

    world.switch(&mira, Addon::Github, false).await;
    let asked = || world.net.count("github.com");
    let before = asked();
    let body = json!({
        "action": "review_requested", "requested_reviewer": {"id": 1}, "sender": {"id": 2},
        "repository": {"full_name": "octo/app"},
    });
    let hook = |key| Hook {
        event: "pull_request",
        delivery: "d-1",
        key,
    };
    assert_eq!(deliver(&world, &hook("guess"), &body).await, 403);
    assert_eq!(deliver(&world, &hook(HOOK), &body).await, 204);
    // Longer than a comment is kept that has nothing to wait for.
    for _ in 0..8 {
        world.advance(DAY);
        world.drain().await;
    }
    assert_eq!(asked(), before);
    for (rows, left) in [
        ("connections WHERE tokens IS NOT NULL", 2),
        ("github_queue", 1),
        ("github_comments WHERE letter IS NOT NULL", 1),
        ("github_deliveries", 0),
        ("jobs WHERE kind LIKE 'github.%' AND error IS NOT NULL", 0),
    ] {
        assert_eq!(world.count(rows).await, left, "{rows}");
    }
    assert_eq!(sent(&world, &mira, &id).await, Sent::Sending);
    // Nobody can use it, and everyone can still leave.
    let refused = "denied";
    world.query(&mira, &GetQueue {}).await.refused(refused);
    world
        .command(&mira, &RefreshQueue {})
        .await
        .refused(refused);
    let command = SendComment {
        account: "2".into(),
        repository: "octo/app".into(),
        number: 1,
        body: "Hello".into(),
    };
    world.command(&mira, &command).await.refused(refused);
    let issues = items("octo/app", Kind::Issue);
    world.fetch(&mira, &issues).await.refused(refused);
    let start = world.start(&mira, Service::Github, Access::Read).await;
    start.refused(refused);
    let connection = world.connection(&mira, Service::Github).await;
    assert_eq!(connection.state, State::Unavailable);
    assert!(connection.id.is_some());
    world.disconnect(&theo, Service::Github).await;
    world.drain().await;
    assert_eq!(world.net.octo.lock().unwrap().live(2), 0);

    review(json!([]));
    world.switch(&mira, Addon::Github, true).await;
    world.drain().await;
    world.advance(MINUTE);
    world.drain().await;
    assert!(matches!(sent(&world, &mira, &id).await, Sent::Sent { .. }));
    assert_eq!(on_issue(&world), ["Later"]);
    assert!(queue(&world, &mira).await.items.is_empty());
    let connection = world.connection(&mira, Service::Github).await;
    assert_eq!(connection.state, State::Active);
    assert_eq!(deliver(&world, &hook(HOOK), &body).await, 204);
    assert_eq!(world.count("github_deliveries").await, 1);
    world.server.close().await;
}
