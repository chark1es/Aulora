//! What somebody picked in Drive: who hears of it and for how long, and copies.
use super::{
    drive::{OneConnection, connected, google, picks},
    *,
};
use crate::attachments::tests::world_with;
use aulora_api::files::{
    GetDriveHistory, GetLink, GetPicked, GetTerms, Import, Link, Picked, PickedUse,
};
use google::{Does, Google};

async fn world_of(google: &Google) -> Option<World> {
    let world = world_with(&[("AULORA_DRIVE_ENDPOINT", google.origin.as_str())]).await?;
    use_grants(&world.server.state, std::sync::Arc::new(OneConnection));
    connected(&world).await;
    Some(world)
}

/// A file in Drive with this name and these bytes.
fn put(google: &Google, id: &str, name: &str, bytes: &[u8]) {
    google.create(id, None, bytes);
    google.state().files.get_mut(id).unwrap().name = name.into();
}

async fn seen(world: &World, user: &str) -> Vec<Picked> {
    world.act(user, &GetPicked {}).await.unwrap()
}

fn import(world: &World, n: u32, drive_file: &str) -> Import {
    Import {
        connection: id("connection"),
        drive_file: drive_file.into(),
        file: file(n),
        once: once(world, "copy"),
        place: FilePlace::Private,
        people: vec![],
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_whoever_picked_a_file_hears_of_it_and_for_a_day() {
    let google = Google::start().await;
    put(&google, "plan", "Plan.PDF", &pdf("one"));
    put(&google, "photo", "Harbour.png", b"synthetic");
    google.create_native("doc", None, "document", "Notes");
    google.create_native("form", None, "form", "Survey");
    put(&google, "bin", "Old.pdf", &pdf("old"));
    google.state().files.get_mut("bin").unwrap().trashed = true;
    let Some(world) = world_of(&google).await else {
        return;
    };
    assert!(seen(&world, "mira").await.is_empty());
    picks(
        &world,
        &["plan", "photo", "doc", "form", "bin", "never-there"],
    )
    .await;
    let list = seen(&world, "mira").await;
    let of = |id: &str| list.iter().find(|one| one.drive_file == id).unwrap();
    for (id, name, can) in [
        ("plan", Some("Plan.PDF"), PickedUse::Link),
        ("photo", Some("Harbour.png"), PickedUse::Copy),
        ("doc", Some("Notes"), PickedUse::Google),
        ("form", Some("Survey"), PickedUse::Nothing),
        ("bin", Some("Old.pdf"), PickedUse::Nothing),
        ("never-there", None, PickedUse::Nothing),
    ] {
        let one = of(id).seen.as_ref().unwrap();
        assert_eq!((one.name.as_deref(), one.can), (name, can), "{id}");
        assert_eq!(one.why.is_none(), can == PickedUse::Link, "{id}");
    }
    assert_eq!(
        (list.len(), of("plan").until),
        (6, world.server.now() + DAY)
    );
    assert!(list.iter().all(|one| one.linked.is_none()));
    assert!(seen(&world, "theo").await.is_empty());
    let outside = world.act("stranger", &GetPicked {}).await.unwrap_err();
    assert_eq!(outside.code, Code::Denied);

    // No answer isn't the same as no access.
    google.fault("GET", "/files/plan", Does::Fail(503, "backendError"));
    let list = seen(&world, "mira").await;
    let quiet: Vec<&str> = list
        .iter()
        .filter(|one| one.seen.is_none())
        .map(|one| one.drive_file.as_str())
        .collect();
    assert_eq!(quiet, ["plan"]);

    // A linked one says so, to whoever may read the file here.
    let terms = world.question("mira", GetTerms {}).await.unwrap();
    let link = |file: Id, drive_file: &str| Link {
        connection: id("connection"),
        drive_file: drive_file.into(),
        file,
        place: FilePlace::Private,
        people: vec![],
        agreed: terms.id.clone(),
    };
    // Before that, whoever picked it is told what its history holds.
    let ask = GetDriveHistory {
        connection: id("connection"),
        drive_file: "plan".into(),
    };
    let history = world.act("mira", &ask).await.unwrap();
    assert_eq!((history.versions, history.pinned), (1, 0));
    assert_eq!((history.headroom, history.early_purge), (180, false));
    let theirs = world.act("theo", &ask).await.unwrap_err();
    assert_eq!(theirs.code, Code::Invalid);
    let made = world.act("mira", &link(file(1), "plan")).await.unwrap();
    let after = world.act("mira", &GetLink { link: made.clone() }).await;
    assert_eq!(after.unwrap().history, history);
    let list = seen(&world, "mira").await;
    let plan = list.iter().find(|one| one.drive_file == "plan").unwrap();
    assert_eq!(plan.linked, Some(file(1)));
    // Nobody else learns that this file is linked to that one.
    let (theo, _) = world.server.sign_in("theo").await;
    let mut said = vec![];
    for drive_file in ["plan", "photo"] {
        let asked = link(file(1), drive_file);
        let refused = crate::files::picked::may_link(&world.server.state, &theo, &asked).await;
        let refused = refused.unwrap_err().into_failure();
        said.push((refused.code, refused.message));
    }
    assert_eq!(said[0], said[1]);

    // A day later there is nothing to see or to use, and then not even the rows.
    world.server.advance(DAY);
    assert!(seen(&world, "mira").await.is_empty());
    let late = world.act("mira", &link(file(2), "bin")).await.unwrap_err();
    assert_eq!(late.code, Code::Invalid);
    assert!(late.message.contains("again"), "{}", late.message);
    let late = world.act("mira", &import(&world, 2, "photo")).await;
    assert_eq!(late.unwrap_err().code, Code::Invalid);
    // What is linked already stays so, also when the answer was lost.
    let again = world.act("mira", &link(file(1), "plan")).await.unwrap();
    assert_eq!(again, made);
    world.job("connections.prune").await;
    let left = "SELECT count(*) FROM connection_picks";
    assert_eq!(world.count(left).await, 0);

    // Nothing of a connection that Google ended.
    picks(&world, &["photo"]).await;
    assert_eq!(seen(&world, "mira").await.len(), 1);
    world
        .sql("UPDATE connections SET lost = 'revoked', tokens = NULL")
        .await;
    assert!(seen(&world, "mira").await.is_empty());
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_is_made_once_and_has_nothing_to_do_with_drive() {
    let google = Google::start().await;
    put(&google, "list", "List\u{7}.csv", b"a,b\n1,2\n");
    put(&google, "odd", "archive.bin", b"\xff\x00\xfe");
    put(&google, "fake", "fake.pdf", b"no PDF\0");
    put(&google, "doc", "Notes", b"synthetic");
    google.state().files.get_mut("doc").unwrap().mime =
        "application/vnd.google-apps.document".into();
    let Some(world) = world_of(&google).await else {
        return;
    };
    let mut wanted = import(&world, 1, "list");
    wanted.place = open_channel();
    let unpicked = world.act("mira", &wanted).await.unwrap_err();
    assert_eq!(unpicked.code, Code::Invalid);
    picks(&world, &["list", "odd", "fake", "doc"]).await;
    // The pick is Mira's. Nobody else gets the file with it.
    let theirs = world.act("theo", &wanted).await.unwrap_err();
    assert_eq!(theirs.code, Code::Invalid);

    let (one, two) = tokio::join!(world.act("mira", &wanted), world.act("mira", &wanted));
    let made = one.unwrap();
    assert_eq!(two.unwrap(), made);
    let opened = world.open("theo", 1).await.unwrap();
    assert_eq!(
        (opened.file.name.as_deref(), opened.file.format),
        (Some("List.csv"), Format::Text)
    );
    assert!(opened.links.is_empty());
    assert_eq!(world.read("theo", 1).await, b"a,b\n1,2\n");
    // The answer was lost, and by now the file in Drive is another and the pick is over.
    google.write("list", b"changed", "account-theo");
    world.server.advance(2 * DAY);
    assert_eq!(world.act("mira", &wanted).await.unwrap(), made);
    assert_eq!(world.count("SELECT count(*) FROM file_revisions").await, 1);
    assert_eq!(world.read("mira", 1).await, b"a,b\n1,2\n");
    // Something else under the same ID doesn't take its place.
    picks(&world, &["list", "odd", "fake", "doc"]).await;
    let other = import(&world, 1, "list");
    assert!(world.act("mira", &other).await.is_err());
    assert_eq!(world.count("SELECT count(*) FROM file_revisions").await, 1);

    let refused = world.act("mira", &import(&world, 2, "doc")).await;
    assert_eq!(refused.unwrap_err().code, Code::Invalid);
    assert_eq!(code(world.open("mira", 2).await), Code::NotFound);
    // Every other kind of file can be copied, and only its bytes say what it is.
    let film = b"\0\0\0\x18ftypqt  \0\0\x02\0qt  qt  ".as_slice();
    put(&google, "film", "Lake", film);
    picks(&world, &["odd", "fake", "film"]).await;
    for (n, drive_file, format) in [
        (4, "odd", Format::Other),
        (5, "fake", Format::Other),
        (6, "film", Format::Film),
    ] {
        let copied = import(&world, n, drive_file);
        world.act("mira", &copied).await.unwrap();
        let opened = world.open("mira", n).await.unwrap();
        assert_eq!(opened.file.format, format, "{drive_file}");
        assert!(opened.links.is_empty());
    }
    // Not into a channel that they don't see.
    world
        .sql("DELETE FROM channel_members WHERE user_id = 'mira'")
        .await;
    let mut hidden = import(&world, 3, "list");
    hidden.place = secret();
    assert!(world.act("mira", &hidden).await.is_err());

    assert_eq!(world.count("SELECT count(*) FROM drive_links").await, 0);
    {
        let state = google.state();
        assert!(state.violations.is_empty(), "{:?}", state.violations);
        assert!(state.seen.iter().all(|request| request.method == "GET"));
    }
    // Whoever may not read the file any more doesn't even learn that it was made.
    world
        .sql("DELETE FROM members WHERE user_id = 'mira'")
        .await;
    assert!(world.act("mira", &wanted).await.is_err());
    world.server.close().await;
}

/// A link of this file in Drive to a private one of Mira's.
async fn link_of(world: &World, drive_file: &str, n: u32) -> Link {
    let terms = world.question("mira", GetTerms {}).await.unwrap();
    Link {
        connection: id("connection"),
        drive_file: drive_file.into(),
        file: file(n),
        place: FilePlace::Private,
        people: vec![],
        agreed: terms.id,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_never_takes_the_place_of_somebody_else_s_file() {
    let google = Google::start().await;
    put(&google, "plan", "Plan.pdf", &pdf("from Drive"));
    let Some(world) = world_of(&google).await else {
        return;
    };
    world.make("theo", 1, FilePlace::Private, vec![]).await;
    picks(&world, &["plan"]).await;
    let taken = link_of(&world, "plan", 1).await;
    let refused = world.act("mira", &taken).await.unwrap_err();
    assert_eq!(refused.code, Code::NotFound, "nor does it say whose it is");
    assert_eq!(world.count("SELECT count(*) FROM drive_links").await, 0);
    assert_eq!(code(world.open("mira", 1).await), Code::NotFound);
    assert_eq!(world.read("theo", 1).await, pdf("one"));
    // The pick is still good for a file of one's own.
    let own = link_of(&world, "plan", 2).await;
    world.act("mira", &own).await.unwrap();
    assert_eq!(world.read("mira", 2).await, pdf("from Drive"));
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_waits_for_room_before_it_fetches_the_file() {
    let google = Google::start().await;
    put(&google, "plan", "Plan.pdf", &pdf("from Drive"));
    let Some(world) = world_of(&google).await else {
        return;
    };
    picks(&world, &["plan"]).await;
    let asked = link_of(&world, "plan", 1).await;
    // Two of Mira's changes hold a whole file each. That is all that one person has.
    let (files, mira) = (world.server.state.files(), id("mira"));
    let one = files.room(&mira).await.unwrap();
    let _two = files.room(&mira).await.unwrap();
    // Dropped before the server closes, which takes the world apart.
    let mut linking = Box::pin(world.act("mira", &asked));
    let half = std::time::Duration::from_millis(500);
    let early = tokio::time::timeout(half, &mut linking).await;
    assert!(early.is_err(), "{early:?}");
    assert!(google.seen("/files/plan").is_empty(), "no byte is here yet");
    drop(one);
    let linked = linking.as_mut().await;
    drop(linking);
    linked.unwrap();
    assert_eq!(world.read("mira", 1).await, pdf("from Drive"));
    world.server.close().await;
}

/// The file comes from Google for a while. Whoever manages the workspace no more by then links
/// nothing into a channel.
#[tokio::test(flavor = "multi_thread")]
async fn a_right_that_ends_during_the_download_ends_the_link_too() {
    let google = Google::start().await;
    put(&google, "plan", "Plan.pdf", &pdf("from Drive"));
    let Some(world) = world_of(&google).await else {
        return;
    };
    picks(&world, &["plan"]).await;
    let manages = async |is: bool| {
        let sql = format!("UPDATE members SET owner = {is} WHERE user_id = 'mira'");
        world.sql(&sql).await;
    };
    manages(true).await;
    let mut asked = link_of(&world, "plan", 1).await;
    asked.place = open_channel();
    let (files, mira) = (world.server.state.files(), id("mira"));
    let one = files.room(&mira).await.unwrap();
    let _two = files.room(&mira).await.unwrap();
    // Dropped before the server closes, which takes the world apart.
    let mut linking = Box::pin(world.act("mira", &asked));
    let half = std::time::Duration::from_millis(500);
    let early = tokio::time::timeout(half, &mut linking).await;
    assert!(early.is_err(), "it waits for room: {early:?}");
    manages(false).await;
    drop(one);
    let linked = linking.as_mut().await;
    drop(linking);
    assert!(linked.is_err(), "{linked:?}");
    assert_eq!(world.count("SELECT count(*) FROM drive_links").await, 0);
    assert_eq!(code(world.open("mira", 1).await), Code::NotFound);
    world.server.close().await;
}
