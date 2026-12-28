//! Files of every channel in one list, and finding them by name.
use super::*;
use aulora_api::files::Search;

async fn recent(world: &World, user: &str) -> Vec<Id> {
    let list = List {
        place: Shelf::Recent,
        after: None,
    };
    let page = world.question(user, list).await.unwrap();
    page.files.into_iter().map(|file| file.id).collect()
}

async fn find(world: &World, user: &str, text: &str) -> Result<Vec<Id>> {
    let search = Search {
        text: text.into(),
        after: None,
    };
    let page = world.question(user, search).await?;
    Ok(page.files.into_iter().map(|file| file.id).collect())
}

#[tokio::test(flavor = "multi_thread")]
async fn everybody_finds_what_they_may_read_and_nothing_else() {
    let Some(world) = world().await else { return };
    for (n, user, place, people, name) in [
        (1, "mira", secret(), vec![], "Übersicht Hafen.pdf"),
        (
            2,
            "mira",
            FilePlace::Private,
            vec![person("vera", false)],
            "Budget 2027.pdf",
        ),
        (3, "theo", FilePlace::Private, vec![], "Mein Hafen.pdf"),
        (4, "theo", open_channel(), vec![], "Hafen, final.pdf"),
        (5, "theo", open_channel(), vec![], "Hafen weg.pdf"),
    ] {
        world.make(user, n, place, people).await;
        let rename = Rename {
            file: file(n),
            name: name.into(),
        };
        world.run(user, rename).await.unwrap();
        world.server.advance(1000);
    }
    let gone = api::Delete { file: file(5) };
    world.run("theo", gone).await.unwrap();
    for (user, files) in [
        ("mira", vec![4, 2, 1]),
        ("theo", vec![4, 3, 1]),
        ("vera", vec![4, 2]),
        ("owner", vec![4]),
    ] {
        let files: Vec<Id> = files.into_iter().map(file).collect();
        assert_eq!(recent(&world, user).await, files, "{user}");
    }
    // Any case, any order, and every word.
    assert_eq!(
        find(&world, "theo", "hafen").await.unwrap(),
        [file(4), file(3), file(1)]
    );
    assert_eq!(
        find(&world, "theo", " HAFEN  übersicht ").await.unwrap(),
        [file(1)]
    );
    assert_eq!(find(&world, "vera", "hafen").await.unwrap(), [file(4)]);
    assert_eq!(find(&world, "vera", "2027").await.unwrap(), [file(2)]);
    assert!(find(&world, "vera", "%").await.unwrap().is_empty());
    for wrong in ["", " \n", &"a".repeat(201)] {
        assert_eq!(code(find(&world, "vera", wrong).await), Code::Invalid);
    }
    let outside = find(&world, "stranger", "hafen").await;
    assert_eq!(code(outside), Code::Denied);

    // Out of the channel, and it is gone from both.
    world
        .sql("DELETE FROM channel_members WHERE user_id = 'theo'")
        .await;
    assert_eq!(recent(&world, "theo").await, [file(4), file(3)]);
    assert!(find(&world, "theo", "übersicht").await.unwrap().is_empty());
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_search_goes_on_where_the_last_request_stopped() {
    let Some(world) = world().await else { return };
    world.make("mira", 1, FilePlace::Private, vec![]).await;
    // Sixty newer ones, whose names can't even be opened.
    world
        .sql(
            "INSERT INTO files SELECT md5(i::text), 'workspace', '', 'pdf' FROM generate_series(1, 60) i;
             INSERT INTO file_details SELECT md5(i::text), 'mira', NULL, 1 FROM generate_series(1, 60) i;
             INSERT INTO file_objects (key, file_id, state, lease_until)
                SELECT 'x/' || i, md5(i::text), 'staged', 0 FROM generate_series(1, 60) i;
             INSERT INTO file_revisions (file_id, author, save_id, object_key, digest, length, created_at)
                SELECT md5(i::text), 'mira', 's', 'x/' || i, decode(repeat('00', 32), 'hex'), 1,
                    9000000000000000 + i / 2
                FROM generate_series(1, 60) i;
             INSERT INTO file_heads SELECT file_id, id, 0 FROM file_revisions WHERE save_id = 's'",
        )
        .await;
    let (mut after, mut requests, mut found) = (None, 0, Vec::new());
    loop {
        let search = Search {
            text: "plan".into(),
            after,
        };
        let page = world.question("mira", search).await.unwrap();
        found.extend(page.files.into_iter().map(|file| file.id));
        requests += 1;
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    assert_eq!((requests, found), (2, vec![file(1)]));
    world.server.close().await;
}
