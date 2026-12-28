//! GitHub links in messages: what everyone sees, and who decides that.
use super::world::{HOUR, Person, World};
use aulora_api::{
    Id, Server,
    access::{Permission, Permissions},
    chat::{Delete, Edit, SendMessage},
    connections::{Access, Service},
    github::{Card, GetCards, GetPreview, Preview, ShareLink, Shared, UnshareLink},
};
use serde_json::json;

const PLAN: &str = "https://github.com/octo/secret/issues/3";

/// Mira sees a private repository, and Theo doesn't. Both read `general`. Only
/// Mira is in `closed`.
async fn world() -> Option<(World, Person, Person)> {
    let world = World::new().await?;
    {
        let mut octo = world.net.octo.lock().unwrap();
        octo.person(1, "mira");
        octo.repo("octo/secret", true, &[1]);
        for number in 3..10 {
            octo.open("octo/secret", number, false, 1, &format!("Plan {number}"));
        }
    }
    let everyone = Permissions::of(&[
        Permission::ViewChannel,
        Permission::SendMessages,
        Permission::ReadHistory,
    ]);
    let (mira, theo) = (world.member("mira").await, world.member("theo").await);
    let bits = everyone.bits();
    for sql in [
        format!("UPDATE roles SET permissions = {bits} WHERE id = 'everyone'").as_str(),
        "INSERT INTO channels (id, kind, private, created_at)
         VALUES ('general', 'text', false, 1), ('closed', 'text', true, 1)",
        "INSERT INTO channel_members VALUES ('closed', 'mira', 1)",
    ] {
        world.sql(sql).await;
    }
    world
        .connect(&mira, Service::Github, Access::Write, "1")
        .await;
    Some((world, mira, theo))
}

async fn send(world: &World, person: &Person, channel: &str, body: &str) -> Id {
    let command: SendMessage =
        serde_json::from_value(json!({"channel": channel, "body": body, "attachments": [],
            "mentions": {}, "thread": null, "replyTo": null}))
        .unwrap();
    let sent = world.command(person, &command).await.ok();
    serde_json::from_value(sent.body["id"].clone()).unwrap()
}

async fn preview(world: &World, person: &Person, url: &str) -> Preview {
    let get = GetPreview { url: url.into() };
    world.fetch(person, &get).await.read()
}

fn share(message: &Id, preview: &Preview) -> ShareLink {
    ShareLink {
        message: message.clone(),
        preview: preview.id.clone(),
    }
}

async fn cards(world: &World, person: &Person, message: &Id) -> Vec<Shared> {
    let messages = vec![message.clone()];
    let cards: Vec<Card> = world.query(person, &GetCards { messages }).await.read();
    cards.into_iter().map(|card| card.shared).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_title_shows_only_after_its_author_agreed() {
    let Some((world, mira, theo)) = world().await else {
        return;
    };
    let message = send(&world, &mira, "general", &format!("See {PLAN}.")).await;
    world.drain().await;
    // A link alone gives nothing away, not even to its author's readers.
    assert!(cards(&world, &theo, &message).await.is_empty());

    let mut socket = world.server.connect(&theo.token).await;
    socket.subscribe("chat:general", None).await;
    while !matches!(socket.next().await, Some(Server::Ready { .. })) {}
    let seen = preview(&world, &mira, PLAN).await;
    world.command(&mira, &share(&message, &seen)).await.ok();
    let Some(Server::Event { kind, data, .. }) = socket.next().await else {
        panic!("no event");
    };
    // The event has no title in it.
    assert_eq!(kind, "github");
    assert_eq!(data, Some(json!({"message": message})));
    let shown = cards(&world, &theo, &message).await;
    assert_eq!(shown, std::slice::from_ref(&seen.shared));
    assert_eq!(shown[0].title, "Plan 3");
    let leaked = "github_cards c WHERE to_jsonb(c)::text LIKE '%Plan%'";
    assert_eq!(world.count(leaked).await, 0);

    // The preview worked once. Another one brings the title of now.
    let again = share(&message, &seen);
    world.command(&mira, &again).await.refused("invalid");
    {
        let mut octo = world.net.octo.lock().unwrap();
        octo.change("octo/secret", 3, "title", "Plan 3b".into());
    }
    let now = preview(&world, &mira, PLAN).await;
    world.command(&mira, &share(&message, &now)).await.ok();
    let shown = cards(&world, &theo, &message).await;
    assert_eq!((shown.len(), shown[0].title.as_str()), (1, "Plan 3b"));

    // It was shared on purpose, so it stays when her account goes.
    world.disconnect(&mira, Service::Github).await;
    assert_eq!(cards(&world, &theo, &message).await.len(), 1);
    let unshare = UnshareLink {
        message: message.clone(),
        url: PLAN.into(),
    };
    world.command(&theo, &unshare).await.refused("denied");
    world.command(&mira, &unshare).await.ok();
    assert!(cards(&world, &theo, &message).await.is_empty());
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_shares_for_others_or_what_is_not_there() {
    let Some((world, mira, theo)) = world().await else {
        return;
    };
    let hers = send(&world, &mira, "general", PLAN).await;
    let his = send(&world, &theo, "general", PLAN).await;
    let plain = send(&world, &mira, "general", "No link").await;
    let seen = preview(&world, &mira, PLAN).await;
    // Not with someone else's preview, and not under someone else's message.
    let stolen = world.command(&theo, &share(&his, &seen)).await;
    stolen.refused("invalid");
    world
        .command(&mira, &share(&his, &seen))
        .await
        .refused("denied");
    world
        .command(&mira, &share(&plain, &seen))
        .await
        .refused("invalid");
    let missing = share(&Id::new("missing").unwrap(), &seen);
    world.command(&mira, &missing).await.refused("not_found");
    // None of that used the preview up.
    world.command(&mira, &share(&hers, &seen)).await.ok();

    let urls: Vec<String> = (3..10)
        .map(|number| format!("https://github.com/octo/secret/issues/{number}"))
        .collect();
    let many = send(&world, &mira, "general", &urls.join(" ")).await;
    for (at, url) in urls.iter().take(6).enumerate() {
        let seen = preview(&world, &mira, url).await;
        let answer = world.command(&mira, &share(&many, &seen)).await;
        if at < 5 {
            answer.ok();
        } else {
            answer.refused("invalid");
        }
    }
    assert_eq!(cards(&world, &theo, &many).await.len(), 5);

    // In a timeout nobody shows anything new.
    let seen = preview(&world, &mira, PLAN).await;
    let until = world.server.now() + HOUR;
    world
        .sql(&format!("UPDATE members SET timeout_until = {until}"))
        .await;
    world
        .command(&mira, &share(&hers, &seen))
        .await
        .refused("denied");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_card_goes_with_its_link_its_message_and_the_right_to_read() {
    let Some((world, mira, theo)) = world().await else {
        return;
    };
    let shared = async |channel: &str| {
        let body = format!("{PLAN} and more");
        let message = send(&world, &mira, channel, &body).await;
        let seen = preview(&world, &mira, PLAN).await;
        world.command(&mira, &share(&message, &seen)).await.ok();
        message
    };
    let closed = shared("closed").await;
    assert_eq!(cards(&world, &mira, &closed).await.len(), 1);
    assert!(cards(&world, &theo, &closed).await.is_empty());
    world.sql("DELETE FROM channel_members").await;
    assert!(cards(&world, &mira, &closed).await.is_empty());

    let edited = shared("general").await;
    let edit = |body: &str| Edit {
        message: edited.clone(),
        body: body.into(),
    };
    let kept = format!("Look: {PLAN}/");
    world.command(&mira, &edit(&kept)).await.ok();
    assert_eq!(cards(&world, &theo, &edited).await.len(), 1);
    world.command(&mira, &edit("Never mind")).await.ok();
    assert!(cards(&world, &theo, &edited).await.is_empty());

    let deleted = shared("general").await;
    let delete = Delete {
        message: deleted.clone(),
    };
    world.command(&mira, &delete).await.ok();
    assert!(cards(&world, &theo, &deleted).await.is_empty());
    let left = format!("github_cards WHERE message_id = '{deleted}'");
    assert_eq!(world.count(&left).await, 0);
    let messages = vec![deleted; 101];
    let many = world.query(&theo, &GetCards { messages }).await;
    many.refused("invalid");
    world.server.close().await;
}
