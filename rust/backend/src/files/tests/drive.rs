//! Drive over the server: the engine's jobs, the seam for connections and what people
//! ask of a link, with a stand-in for Google's API.
#[path = "../../../../files/sync/google/tests/google/mod.rs"]
pub(super) mod google;

use super::*;
use crate::{
    attachments::tests::world_with,
    files::{drive::sync, grants::Asked},
};
use aulora_api::access::{Addon, SetAddon};
use aulora_api::files::{
    Decide, DriveLink, Ending, FilePlace, GetLink, GetNotices, GetPicked, GetTerms, Link,
    LinkState, LinkStep, PreviewDisconnect,
};
use aulora_api::notifications::{Deed, GetForYou, NoticeKind};
use google::{Does, Google};
use std::time::Duration;

/// The connections package, with one connection of Mira's.
pub(super) struct OneConnection;

impl Grants for OneConnection {
    fn owns<'a>(&'a self, _: &'a State, user: &'a Id, connection: &'a Id) -> Asked<'a, ()> {
        Box::pin(async move {
            match (user.as_str(), connection.as_str()) {
                // The second is the same Google account, connected again.
                ("mira", "connection" | "again") => Ok(()),
                _ => Err(Error::not_found()),
            }
        })
    }
    fn token<'a>(
        &'a self,
        _: &'a State,
        connection: &'a Id,
        _: Option<&'a str>,
    ) -> Asked<'a, String, TokenError> {
        Box::pin(async move {
            match connection.as_str() {
                "connection" | "again" => Ok("token-1".into()),
                _ => Err(TokenError::Revoked),
            }
        })
    }
}

/// The row of Mira's connection, for what was picked with it.
pub(super) async fn connected(world: &World) {
    world
        .sql(r#"UPDATE workspace SET settings = '{"addons": ["drive"]}'"#)
        .await;
    world
        .sql(
            "INSERT INTO connections (id, user_id, service, account_id, tokens, client_id,
                created_at, updated_at)
             VALUES ('connection', 'mira', 'google_drive', 'account', 'none', 'client', 0, 0)",
        )
        .await;
}

/// Mira picks these files, now.
pub(super) async fn picks(world: &World, files: &[&str]) {
    sqlx::query(
        "INSERT INTO connection_picks SELECT 'connection', unnest($1::text[]), $2
         ON CONFLICT (connection_id, file_id) DO UPDATE SET picked_at = $2",
    )
    .bind(files)
    .bind(world.server.now())
    .execute(world.server.state.pool())
    .await
    .unwrap();
}

/// Runs the engine until nothing is due, moving the clock on as it waits.
async fn settle(world: &World) {
    let engine = sync(&world.server.state).await.unwrap();
    engine.poll().await.unwrap();
    for _ in 0..300 {
        engine.schedule().await.unwrap();
        if engine.run_next("test").await.unwrap().is_some() {
            continue;
        }
        let now = world.server.now();
        match engine.next_due().await.unwrap() {
            Some(at) if at <= now + 20 * 60 * 1000 => world.server.advance((at - now).max(1)),
            _ => return,
        }
    }
    panic!("the engine never settled");
}

async fn linked(google: &Google) -> Option<(World, Id)> {
    google.create("drive-file", None, &pdf("one"));
    let world = world_with(&[("AULORA_DRIVE_ENDPOINT", google.origin.as_str())]).await?;
    world
        .sql(r#"UPDATE workspace SET settings = '{"addons": ["drive"]}'"#)
        .await;
    let terms = world.question("mira", GetTerms {}).await.unwrap();
    assert!(terms.text.join(" ").contains("90 minutes"));
    let mut link = Link {
        connection: id("connection"),
        drive_file: "drive-file".into(),
        file: file(1),
        place: FilePlace::Private,
        people: vec![],
        agreed: "nothing".into(),
    };
    let unread = world.act("mira", &link).await.unwrap_err();
    assert_eq!(unread.code, Code::Invalid);
    link.agreed = terms.id;
    // Without the package that keeps tokens there is no Drive, and all else works.
    let without = world.act("mira", &link).await.unwrap_err();
    assert_eq!(without.code, Code::Invalid);
    use_grants(&world.server.state, std::sync::Arc::new(OneConnection));
    let theirs = world.act("theo", &link).await.unwrap_err();
    assert_eq!(theirs.code, Code::NotFound);
    link.place = open_channel();
    let alone = world.act("mira", &link).await.unwrap_err();
    assert_eq!(
        alone.code,
        Code::Denied,
        "a channel needs who manages the workspace"
    );
    link.place = FilePlace::Private;
    connected(&world).await;
    let unpicked = world.act("mira", &link).await.unwrap_err();
    assert_eq!(unpicked.code, Code::Invalid, "nobody picked it");
    picks(&world, &["drive-file"]).await;
    let made = world.act("mira", &link).await.unwrap();
    assert_eq!(world.act("mira", &link).await.unwrap(), made, "asked twice");
    Some((world, made))
}

async fn status(world: &World, link: &Id) -> DriveLink {
    let ask = GetLink { link: link.clone() };
    world.act("mira", &ask).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_linked_file_is_the_same_here_and_in_drive() {
    let google = Google::start().await;
    let Some((world, link)) = linked(&google).await else {
        return;
    };
    let opened = world.open("mira", 1).await.unwrap();
    assert_eq!(
        (opened.links, opened.file.name.as_deref()),
        (vec![link.clone()], Some("drive-file.pdf"))
    );
    assert_eq!(world.read("mira", 1).await, pdf("one"));
    world
        .save_as("mira", 1, "a", opened.file.revision, &pdf("two"))
        .await
        .unwrap();
    settle(&world).await;
    assert_eq!(google.head("drive-file"), pdf("two"));
    google.write("drive-file", &pdf("three"), "account-theo");
    settle(&world).await;
    assert_eq!(world.read("mira", 1).await, pdf("three"));
    assert_eq!(status(&world, &link).await.state, LinkState::Active);
    assert!(
        google.state().violations.is_empty(),
        "{:?}",
        google.state().violations
    );
    // No checksum of Drive's is kept as it is.
    for text in ["one", "two", "three"] {
        let plain = google::md5_hex(&pdf(text));
        for (table, column) in [("drive_observations", "md5"), ("drive_links", "pair_md5")] {
            let sql = format!("SELECT count(*) FROM {table} WHERE {column} = '{plain}'");
            assert_eq!(world.count(&sql).await, 0, "{table}");
        }
    }

    // Another audience: nothing goes to Drive before somebody has looked at it.
    let share = world.share(1, vec![person("theo", true)]).await;
    world.run("mira", share).await.unwrap();
    let head = world.open("theo", 1).await.unwrap().file.revision;
    world
        .save_as("theo", 1, "b", head, &pdf("four"))
        .await
        .unwrap();
    settle(&world).await;
    let waiting = status(&world, &link).await;
    assert_eq!(waiting.state, LinkState::Stopped);
    assert_eq!(google.head("drive-file"), pdf("three"));
    let approve = Decide {
        link: link.clone(),
        step: LinkStep::Approve {
            audience: waiting.audience.unwrap(),
        },
    };
    assert!(world.act("vera", &approve).await.is_err());
    world.act("mira", &approve).await.unwrap();
    settle(&world).await;
    assert_eq!(google.head("drive-file"), pdf("four"));

    // Whoever holds the grant leaves: nothing crosses in their name any more, in
    // either direction, and the file stays with the others.
    world
        .sql("DELETE FROM members WHERE user_id = 'mira'")
        .await;
    google.write("drive-file", &pdf("five"), "account-theo");
    settle(&world).await;
    let stopped = "SELECT count(*) FROM drive_halts WHERE state = 'stopped' AND closed_at IS NULL";
    assert!(world.count(stopped).await > 0);
    let head = world.open("theo", 1).await.unwrap().file.revision;
    assert_eq!(world.read("theo", 1).await, pdf("four"));
    world
        .save_as("theo", 1, "c", head, &pdf("six"))
        .await
        .unwrap();
    settle(&world).await;
    assert_eq!(google.head("drive-file"), pdf("five"));
    world.server.close().await;
}

/// While no worker comes, the link says since when it waits, and so does the overview for owners.
#[tokio::test(flavor = "multi_thread")]
async fn a_save_that_waits_for_its_turn_is_seen_and_goes_by_itself() {
    let google = Google::start().await;
    let Some((world, link)) = linked(&google).await else {
        return;
    };
    settle(&world).await;
    let head = world.open("mira", 1).await.unwrap().file.revision;
    let two = pdf("two");
    world.save_as("mira", 1, "a", head, &two).await.unwrap();
    let engine = sync(&world.server.state).await.unwrap();
    engine.schedule().await.unwrap();
    let since = world.server.now();
    let late = async || {
        let state = &world.server.state;
        let mut db = state.pool().acquire().await.unwrap();
        let queue = crate::operations::Queue::read(state, &mut db).await;
        let late = queue.unwrap().late.into_iter();
        late.filter(|(lane, _)| *lane == crate::Lane::Outside)
            .map(|(_, at)| at)
            .min()
    };
    // The server's own jobs of that lane aren't what this is about.
    world.sql("DELETE FROM jobs").await;
    assert_eq!(late().await, None);
    world.server.advance(15 * 60 * 1000);
    assert_eq!(status(&world, &link).await.waiting_since, Some(since));
    assert_eq!(late().await, Some(since));
    settle(&world).await;
    assert_eq!(google.head("drive-file"), two);
    assert_eq!(status(&world, &link).await.waiting_since, None);
    world.sql("DELETE FROM jobs").await;
    assert_eq!(late().await, None);
    world.server.close().await;
}

/// Whoever may use a linked file writes to Drive in Mira's name. So somebody new in a private
/// channel stops the link, and nobody but Mira lets it go on.
#[tokio::test(flavor = "multi_thread")]
async fn new_people_in_a_channel_wait_for_whose_account_it_is() {
    let google = Google::start().await;
    let Some((world, link)) = linked(&google).await else {
        return;
    };
    world
        .sql("UPDATE members SET owner = true WHERE user_id IN ('mira', 'theo')")
        .await;
    let into = |place| Move {
        file: file(1),
        place,
        looked: None,
    };
    let turn = async |text: &str| {
        google.write("drive-file", &pdf(text), "account-mira");
        settle(&world).await;
        status(&world, &link).await
    };
    let approve = |audience: Option<String>| Decide {
        link: link.clone(),
        step: LinkStep::Approve {
            audience: audience.unwrap(),
        },
    };
    world.run("mira", into(secret())).await.unwrap();
    let waiting = turn("two").await;
    assert_eq!(waiting.state, LinkState::Stopped);
    // Theo can change the file and manages the workspace, and still can't agree for Mira.
    let ask = GetLink { link: link.clone() };
    let seen = world.act("theo", &ask).await.unwrap();
    assert_eq!((seen.state, seen.audience), (LinkState::Stopped, None));
    assert_eq!(seen.holder, Some(id("mira")), "whom to ask");
    let theirs = approve(waiting.audience.clone());
    let refused = world.act("theo", &theirs).await.unwrap_err();
    assert_eq!(refused.code, Code::Denied);
    let told = world.question("mira", GetNotices {}).await.unwrap();
    let access = told.iter().filter(|notice| notice.kind == "access");
    assert_eq!(access.count(), 1, "{told:?}");
    world.act("mira", &theirs).await.unwrap();
    assert_eq!(turn("three").await.state, LinkState::Active);

    // Vera comes into the channel.
    world
        .sql("INSERT INTO channel_members VALUES ('secret', 'vera', 1)")
        .await;
    let waiting = turn("four").await;
    assert_eq!(waiting.state, LinkState::Stopped);
    assert_eq!(world.read("vera", 1).await, pdf("three"));
    world.act("mira", &approve(waiting.audience)).await.unwrap();
    settle(&world).await;
    assert_eq!(world.read("vera", 1).await, pdf("four"));

    // The same channel is opened to the whole workspace. Those are other readers too.
    world
        .sql("UPDATE channels SET private = false WHERE id = 'secret'")
        .await;
    let waiting = turn("opened").await;
    assert_eq!(waiting.state, LinkState::Stopped);
    assert_eq!(world.read("mira", 1).await, pdf("four"));
    world.act("mira", &approve(waiting.audience)).await.unwrap();
    settle(&world).await;
    assert_eq!(world.read("mira", 1).await, pdf("opened"));

    // An open channel is open to all, also to who joins the workspace later.
    world.run("mira", into(open_channel())).await.unwrap();
    let waiting = turn("five").await;
    assert_eq!(waiting.state, LinkState::Stopped);
    world.act("mira", &approve(waiting.audience)).await.unwrap();
    world
        .sql("INSERT INTO members (user_id, owner, joined_at) VALUES ('stranger', false, 9)")
        .await;
    assert_eq!(turn("six").await.state, LinkState::Active);
    world.server.close().await;
}

/// The versions that nobody has decided about yet, by the reason why they are missing.
async fn undecided(world: &World, link: &Id, reason: &str) -> i64 {
    let gaps = status(world, link).await.gaps;
    let open = gaps
        .iter()
        .find(|gap| !gap.reviewed && gap.reason.starts_with(reason));
    open.unwrap_or_else(|| panic!("no {reason} in {gaps:?}")).id
}

/// Each decision goes through the server: bytes for a version that couldn't be fetched, a loss
/// that is accepted, and an upload of which nobody knows whether it arrived.
#[tokio::test(flavor = "multi_thread")]
async fn a_person_decides_about_what_is_missing_or_in_doubt() {
    let google = Google::start().await;
    let Some((world, link)) = linked(&google).await else {
        return;
    };
    let save = async |save: &str, text: &str| {
        let head = world.open("mira", 1).await.unwrap().file.revision;
        let saved = world.save_as("mira", 1, save, head, &pdf(text)).await;
        saved.unwrap();
        settle(&world).await;
    };
    // Somebody saves in Drive while the upload ends, and Drive doesn't let Aulora keep that.
    let displaces = |text: &str| {
        let raced = ("drive-file".to_owned(), pdf(text));
        google.state().before_final.push_back(raced);
        google.fault("PATCH", "/revisions/", Does::Fail(403, "synthetic"));
    };
    let decide = |step| Decide {
        link: link.clone(),
        step,
    };

    displaces("theirs");
    save("a", "ours").await;
    let gap = undecided(&world, &link, "G3").await;
    let supply = async |text: &str| {
        let upload = world.upload_own("mira", &pdf(text)).await;
        decide(LinkStep::Supply { gap, upload })
    };
    let other = supply("something else").await;
    assert_eq!(
        world.act("mira", &other).await.unwrap_err().code,
        Code::Invalid
    );
    let right = supply("theirs").await;
    assert!(world.act("theo", &right).await.is_err(), "it isn't theirs");
    world.act("mira", &right).await.unwrap();
    // It waits beside the current one, as if it had been fetched.
    let file = world.open("mira", 1).await.unwrap().file;
    assert_eq!(file.conflicts, 1);
    assert_eq!(world.read("mira", 1).await, pdf("ours"));

    displaces("theirs again");
    save("b", "ours again").await;
    let gap = undecided(&world, &link, "G3").await;
    let accepts = decide(LinkStep::Acknowledge { gap });
    world.act("mira", &accepts).await.unwrap();
    let gaps = status(&world, &link).await.gaps;
    let lost = gaps.iter().filter(|gap| gap.reason.starts_with("G3"));
    assert!(lost.clone().count() == 2 && lost.clone().all(|gap| gap.reviewed));

    // The answer to an upload breaks off, so nothing goes on before somebody has looked.
    google.fault("PUT", "/upload/", Does::Break);
    save("c", "in doubt").await;
    assert_eq!(status(&world, &link).await.state, LinkState::Stopped);
    let gap = undecided(&world, &link, "G8").await;
    let accepts = decide(LinkStep::Acknowledge { gap });
    let refused = world.act("mira", &accepts).await.unwrap_err();
    assert_eq!(refused.code, Code::Invalid, "that isn't a loss");
    let looked = decide(LinkStep::Review { gap });
    world.act("mira", &looked).await.unwrap();
    settle(&world).await;
    assert_eq!(status(&world, &link).await.state, LinkState::Active);
    assert_eq!(google.head("drive-file"), pdf("in doubt"));
    assert_eq!(world.read("mira", 1).await, pdf("in doubt"));
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn drive_s_jobs_run_among_the_server_s() {
    let google = Google::start().await;
    let Some((world, link)) = linked(&google).await else {
        return;
    };
    let head = world.open("mira", 1).await.unwrap().file.revision;
    google.write("drive-file", &pdf("theirs"), "account-theo");
    world
        .save_as("mira", 1, "a", head, &pdf("ours"))
        .await
        .unwrap();
    // The save asked for a turn of the engine. The clock goes on while it runs.
    world
        .sql("DELETE FROM jobs WHERE kind <> 'files.drive.now'")
        .await;
    let ticking = async {
        loop {
            tokio::time::sleep(Duration::from_millis(10)).await;
            world.server.advance(10);
        }
    };
    tokio::select! {
        ran = run_next(&world.server.state) => assert!(ran.unwrap()),
        () = ticking => {}
    }
    settle(&world).await;
    let seen = status(&world, &link).await;
    assert_eq!(seen.state, LinkState::Blocked);
    assert!(
        seen.reasons.iter().any(|r| r.starts_with("diverged")),
        "{seen:?}"
    );
    assert!(!seen.is_copy);
    let copy = seen.copy.expect("a copy in Drive");
    assert!(copy.delivered);
    // Its own link can wait for somebody too, so it is among those of the file.
    let copy = copy.link.expect("a link of its own");
    let links = world.open("mira", 1).await.unwrap().links;
    assert_eq!(links, [link.clone(), copy.clone()]);
    assert!(status(&world, &copy).await.is_copy);
    assert_eq!(google.head("drive-file"), pdf("theirs"), "untouched");
    // Whoever saved it hears of it, on their own stream and in their list.
    let notices = world.question("mira", GetNotices {}).await.unwrap();
    assert!(
        notices
            .iter()
            .any(|n| n.kind == "conflict" && n.file == file(1))
    );
    // The same entry is on the list "For you", until they can't read the file any more.
    let conflict = notices.iter().find(|n| n.kind == "conflict").unwrap();
    let listed = async || {
        let all = world.question("mira", GetForYou {}).await.unwrap().entries;
        let mut all = all.into_iter().filter(|one| one.kind == NoticeKind::File);
        all.find(|one| Some(&one.subject) == conflict.entry.as_ref())
    };
    let entry = listed().await.expect("it waits for them");
    assert_eq!((entry.deed, entry.seen), (Deed::Told, false));
    let deleted = "UPDATE file_details SET deleted_at = 1";
    let back = "UPDATE file_details SET deleted_at = NULL";
    world.sql(deleted).await;
    assert_eq!(listed().await, None);
    world.sql(back).await;
    assert!(listed().await.is_some());
    let news =
        "SELECT count(*) FROM stream_events WHERE stream = 'user:mira' AND kind = 'file_notice'";
    assert!(world.count(news).await > 0);
    // The name of the copy is sealed like every other.
    assert_eq!(
        world
            .count("SELECT count(*) FROM drive_copies WHERE name LIKE '%conflict%'")
            .await,
        0
    );
    world.server.close().await;
}

async fn disconnect(world: &World, reviewed: &[Id]) -> Result<()> {
    let reviewed: Vec<String> = reviewed.iter().map(Id::to_string).collect();
    let mut ctx = Ctx::begin(&world.server.state, None).await?;
    disconnecting(&mut ctx, &id("mira"), &reviewed).await?;
    ctx.commit().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_ends_after_a_look_and_comes_back_file_by_file() {
    let google = Google::start().await;
    let Some((world, link)) = linked(&google).await else {
        return;
    };
    let shown = world.question("mira", PreviewDisconnect {}).await.unwrap();
    assert_eq!((shown.len(), &shown[0].link), (1, &link));
    assert_eq!((&shown[0].file, shown[0].unsent), (&file(1), false));
    let others = world.question("theo", PreviewDisconnect {}).await.unwrap();
    assert!(others.is_empty());
    assert_eq!(code(disconnect(&world, &[]).await), Code::Invalid);
    assert_eq!(status(&world, &link).await.state, LinkState::Active);
    disconnect(&world, std::slice::from_ref(&link))
        .await
        .unwrap();
    google.write("drive-file", &pdf("theirs"), "account-theo");
    settle(&world).await;
    assert_eq!(status(&world, &link).await.state, LinkState::Stopped);
    assert_eq!(world.read("mira", 1).await, pdf("one"));

    // The same account under a new connection. Only the file that was picked goes on.
    for (files, state) in [
        (["another"], LinkState::Stopped),
        (["drive-file"], LinkState::Active),
    ] {
        let files = files.map(str::to_owned);
        let mut ctx = Ctx::begin(&world.server.state, None).await.unwrap();
        picked(&mut ctx, &id("mira"), &id("again"), &files)
            .await
            .unwrap();
        ctx.commit().await.unwrap();
        world.job("files.drive.picked").await;
        settle(&world).await;
        assert_eq!(status(&world, &link).await.state, state, "{files:?}");
    }
    assert_eq!(world.read("mira", 1).await, pdf("theirs"));
    assert_eq!(world.count("SELECT count(*) FROM drive_grants").await, 1);

    // A deleted account can't refuse, and frees its Google account.
    let mut ctx = Ctx::begin(&world.server.state, None).await.unwrap();
    ctx.account_ended(&id("mira")).await.unwrap();
    ctx.commit().await.unwrap();
    let left = "SELECT count(*) FROM drive_grants WHERE NOT revoked";
    assert_eq!(world.count(left).await, 0);
    let left = "SELECT count(*) FROM drive_accounts";
    assert_eq!(world.count(left).await, 0);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_server_waits_with_what_comes_from_drive() {
    let google = Google::start().await;
    let Some((world, link)) = linked(&google).await else {
        return;
    };
    settle(&world).await;
    let more = pdf(&"x".repeat(1000));
    leave_room(&world, more.len() - 1).await;
    google.write("drive-file", &more, "account-theo");
    settle(&world).await;
    assert_eq!(world.read("mira", 1).await, pdf("one"));
    // It isn't Drive's fault, so the link stands and waits.
    assert_ne!(status(&world, &link).await.state, LinkState::Stopped);
    leave_room(&world, more.len()).await;
    world.server.advance(HOUR);
    settle(&world).await;
    assert_eq!(world.read("mira", 1).await, more);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restored_copy_leaves_drive_to_the_real_server() {
    let google = Google::start().await;
    let Some((world, _)) = linked(&google).await else {
        return;
    };
    settle(&world).await;
    world
        .sql("UPDATE installation SET held_since = 1, held_reason = 'a test holds it'")
        .await;
    let (pool, settings) = (
        world.server.state.pool().clone(),
        world.server.state.settings().clone(),
    );
    let (_, copy) = crate::start(pool, settings, crate::modules())
        .await
        .unwrap();
    use_grants(&copy, std::sync::Arc::new(OneConnection));
    google.write("drive-file", &pdf("theirs"), "account-theo");
    assert_eq!(code(sync(&copy).await.map(drop)), Code::Conflict);
    world.server.advance(60 * 1000);
    while crate::run_next(&copy).await.unwrap() {}
    assert_eq!(world.read("mira", 1).await, pdf("one"));
    let failed = "SELECT count(*) FROM jobs WHERE kind = 'files.drive' AND error IS NOT NULL";
    assert_eq!(world.count(failed).await, 0);
    // The real one goes on.
    settle(&world).await;
    assert_eq!(world.read("mira", 1).await, pdf("theirs"));
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_version_that_was_lost_stops_its_link_until_the_file_is_saved_again() {
    let google = Google::start().await;
    let Some((world, link)) = linked(&google).await else {
        return;
    };
    let head = world.open("mira", 1).await.unwrap().file.revision;
    let unsent = world.save_as("mira", 1, "a", head, &pdf("two")).await;
    let unsent = unsent.unwrap().revision;
    super::restore::lose(&world, unsent).await;
    settle(&world).await;
    let seen = status(&world, &link).await;
    assert_eq!(seen.state, LinkState::Stopped, "{seen:?}");
    assert!(seen.reasons[0].contains("save the file again"), "{seen:?}");
    assert_eq!(google.head("drive-file"), pdf("one"));
    world
        .save_as("mira", 1, "b", unsent, &pdf("three"))
        .await
        .unwrap();
    let resume = Decide {
        link: link.clone(),
        step: LinkStep::Resume,
    };
    world.act("mira", &resume).await.unwrap();
    settle(&world).await;
    assert_eq!(status(&world, &link).await.state, LinkState::Active);
    assert_eq!(google.head("drive-file"), pdf("three"));
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn turned_off_drive_rests_and_goes_on_where_it_was() {
    let google = Google::start().await;
    let Some((world, link)) = linked(&google).await else {
        return;
    };
    settle(&world).await;
    let switch = async |enabled| {
        let addon = Addon::Drive;
        let set = SetAddon { addon, enabled };
        world.run("owner", set).await.unwrap();
    };
    switch(false).await;
    let head = world.open("mira", 1).await.unwrap().file.revision;
    // The files work without it.
    world
        .save_as("mira", 1, "a", head, &pdf("two"))
        .await
        .unwrap();
    world.server.advance(HOUR);
    while run_next(&world.server.state).await.unwrap() {}
    assert_eq!(google.head("drive-file"), pdf("one"));
    let refused = world.act("mira", &GetLink { link: link.clone() }).await;
    assert_eq!(refused.unwrap_err().code, Code::Denied);
    assert_eq!(
        code(sync(&world.server.state).await.map(drop)),
        Code::Denied
    );
    // Whoever wants to leave still sees what that ends.
    let shown = world.question("mira", PreviewDisconnect {}).await.unwrap();
    assert_eq!(shown.len(), 1);
    // A file that was picked just before waits as well.
    let mut ctx = Ctx::begin(&world.server.state, None).await.unwrap();
    picked(&mut ctx, &id("mira"), &id("again"), &["drive-file".into()])
        .await
        .unwrap();
    ctx.commit().await.unwrap();
    while run_next(&world.server.state).await.unwrap() {}
    let now = world.server.now();
    let picks = |when: &str| {
        format!("SELECT count(*) FROM jobs WHERE kind = 'files.drive.picked' AND run_at {when}")
    };
    assert_eq!(world.count(&picks(&format!("> {now}"))).await, 1);
    for (rows, left) in [
        ("drive_links", 1),
        ("drive_grants WHERE NOT revoked", 1),
        ("drive_halts WHERE closed_at IS NULL", 0),
        (
            "jobs WHERE kind LIKE 'files.drive%' AND error IS NOT NULL",
            0,
        ),
    ] {
        let sql = format!("SELECT count(*) FROM {rows}");
        assert_eq!(world.count(&sql).await, left, "{rows}");
    }

    switch(true).await;
    assert_eq!(world.count(&picks(&format!("<= {now}"))).await, 1);
    settle(&world).await;
    assert_eq!(google.head("drive-file"), pdf("two"));
    assert_eq!(status(&world, &link).await.state, LinkState::Active);
    world.server.close().await;
}

/// Whoever linked the file ends the link, and so does whoever manages it. Everybody else goes on
/// with a file that is only here.
#[tokio::test(flavor = "multi_thread")]
async fn a_link_ends_for_good_after_a_look_at_what_is_open() {
    let google = Google::start().await;
    let Some((world, link)) = linked(&google).await else {
        return;
    };
    world
        .sql("UPDATE members SET owner = true WHERE user_id = 'mira'")
        .await;
    let into = Move {
        file: file(1),
        place: open_channel(),
        looked: None,
    };
    world.run("mira", into).await.unwrap();
    let seen_by = async |user: &str| {
        let ask = GetLink { link: link.clone() };
        world.act(user, &ask).await.unwrap().ending
    };
    let ends = |seen| Decide {
        link: link.clone(),
        step: LinkStep::End { seen },
    };
    assert_eq!(seen_by("mira").await, Some(Ending::default()));
    // Theo reads and changes the file like everybody in the channel.
    assert_eq!(seen_by("theo").await, None);
    let refused = world.act("theo", &ends(Ending::default())).await;
    assert!(refused.is_err());
    // Now Theo manages what is in it.
    world
        .sql("UPDATE members SET owner = true WHERE user_id = 'theo'")
        .await;
    let head = world.open("mira", 1).await.unwrap().file.revision;
    let two = pdf("two");
    world.save_as("mira", 1, "a", head, &two).await.unwrap();
    let open = seen_by("theo").await.unwrap();
    assert!(open.unsent);
    let early = world.act("theo", &ends(Ending::default())).await;
    assert_eq!(early.unwrap_err().code, Code::Invalid);
    let links = world.open("theo", 1).await.unwrap().links;
    assert_eq!(links, std::slice::from_ref(&link));
    let news = format!(
        "SELECT count(*) FROM stream_events WHERE stream = 'file:{}' AND kind = 'details'",
        file(1)
    );
    assert_eq!(world.count(&news).await, 0);
    for _ in 0..2 {
        world.act("theo", &ends(open)).await.unwrap();
    }
    assert!(world.count(&news).await > 0, "open windows hear of it");

    google.write("drive-file", &pdf("theirs"), "account-theo");
    settle(&world).await;
    assert_eq!(world.read("mira", 1).await, two);
    assert_eq!(google.head("drive-file"), pdf("theirs"));
    for user in ["mira", "theo"] {
        let opened = world.open(user, 1).await.unwrap();
        assert!(opened.links.is_empty(), "it isn't linked any more");
    }
    // Mira didn't do it, and hears of it. Theo knows.
    let told = async |user: &str| {
        let all = world.question(user, GetNotices {}).await.unwrap();
        let mut lines = all.into_iter().flat_map(|notice| notice.lines);
        lines.any(|line| line.contains("ended the link"))
    };
    assert!(told("mira").await && !told("theo").await);
    let resume = Decide {
        link: link.clone(),
        step: LinkStep::Resume,
    };
    let back = world.act("mira", &resume).await.unwrap_err();
    assert_eq!(back.code, Code::Invalid);
    // It stops with no connection any more, and can be linked again, to a file of its own.
    let stops = world.question("mira", PreviewDisconnect {}).await.unwrap();
    assert!(stops.is_empty());
    picks(&world, &["drive-file"]).await;
    let picked = world.act("mira", &GetPicked {}).await.unwrap();
    assert_eq!((picked.len(), &picked[0].linked), (1, &None));
    let terms = world.question("mira", GetTerms {}).await.unwrap();
    let again = Link {
        connection: id("connection"),
        drive_file: "drive-file".into(),
        file: file(2),
        place: FilePlace::Private,
        people: vec![],
        agreed: terms.id,
    };
    let made = world.act("mira", &again).await.unwrap();
    assert_ne!(made, link);
    assert_eq!(world.open("mira", 2).await.unwrap().links, [made]);
    assert_eq!(world.read("mira", 2).await, pdf("theirs"));
    assert_eq!(world.read("mira", 1).await, two);
    world.server.close().await;
}

/// Mira owns the file and the Google account, and manages nothing. She has read who is in the
/// channel. Then she moves the file out, agrees, and moves it back in at the same moment.
#[tokio::test(flavor = "multi_thread")]
async fn nobody_agrees_for_a_channel_by_moving_the_file_meanwhile() {
    let google = Google::start().await;
    let Some((world, link)) = linked(&google).await else {
        return;
    };
    let into = async |place| {
        let file = file(1);
        let into = Move {
            file,
            place,
            looked: None,
        };
        world.run("mira", into).await.unwrap();
    };
    settle(&world).await;
    into(open_channel()).await;
    google.write("drive-file", &pdf("two"), "account-mira");
    settle(&world).await;
    let waiting = status(&world, &link).await;
    assert_eq!(waiting.state, LinkState::Stopped);
    let approve = Decide {
        link: link.clone(),
        step: LinkStep::Approve {
            audience: waiting.audience.unwrap(),
        },
    };
    let stands = async || {
        let state = status(&world, &link).await.state;
        assert_eq!(state, LinkState::Stopped);
        assert_eq!(world.read("mira", 1).await, pdf("one"));
    };

    // One after the other, in both orders.
    let refused = world.act("mira", &approve).await.unwrap_err();
    assert_eq!(refused.code, Code::Denied, "it is in the channel");
    into(FilePlace::Private).await;
    let refused = world.act("mira", &approve).await.unwrap_err();
    assert_eq!(refused.code, Code::Invalid, "others read a private file");
    into(open_channel()).await;
    stands().await;

    // Both at once. The answer has read the file's place, and then has to wait for the link.
    into(FilePlace::Private).await;
    let mut held = world.server.state.pool().begin().await.unwrap();
    sqlx::query("SELECT 1 FROM drive_links WHERE id = $1 FOR UPDATE")
        .bind(link.as_str())
        .execute(&mut *held)
        .await
        .unwrap();
    let moment = Duration::from_millis(500);
    // Both are dropped before the server closes, which takes the world apart.
    let mut agreeing = Box::pin(world.act("mira", &approve));
    let early = tokio::time::timeout(moment, &mut agreeing).await;
    assert!(early.is_err(), "it waits: {early:?}");
    let mut moving = Box::pin(into(open_channel()));
    let moved = tokio::time::timeout(moment, &mut moving).await.is_ok();
    held.rollback().await.unwrap();
    let agreed = agreeing.as_mut().await;
    drop(agreeing);
    assert!(agreed.is_err(), "{agreed:?}");
    if !moved {
        moving.as_mut().await;
    }
    drop(moving);
    settle(&world).await;
    stands().await;

    // Somebody who manages the workspace can.
    world
        .sql("UPDATE members SET owner = true WHERE user_id = 'mira'")
        .await;
    world.act("mira", &approve).await.unwrap();
    settle(&world).await;
    assert_eq!(world.read("mira", 1).await, pdf("two"));
    world.server.close().await;
}
