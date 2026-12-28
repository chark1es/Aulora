//! A run that ends anywhere continues, and the result is the same.
use crate::{
    content::workspace,
    world::{World, real, rehearsal},
};
use aulora_backend::import::{Interrupted, Options, Release};

#[tokio::test(flavor = "multi_thread")]
async fn a_move_can_stop_anywhere_and_go_on() {
    let Some(straight) = World::new().await else {
        return;
    };
    let digest = workspace().write(&straight.directory);
    straight.import(&rehearsal(&digest)).await.unwrap();
    let expected = straight.dump().await;

    let broken = World::new().await.unwrap();
    assert_eq!(workspace().write(&broken.directory), digest);
    let mut runs = 0;
    'moving: loop {
        // First it dies inside a transaction, then right after the commit.
        for interrupt in [0, 1] {
            let options = Options {
                interrupt: Some(interrupt),
                ..rehearsal(&digest)
            };
            match broken.import(&options).await {
                Ok(report) => {
                    assert!(report.finished && !report.verified);
                    break 'moving;
                }
                Err(e) => assert!(e.is::<Interrupted>(), "{e:#}"),
            }
            runs += 1;
            assert!(broken.serve().await.is_err(), "half an import was opened");
            assert!(broken.verify(0).await.is_err(), "half an import passed");
        }
    }
    assert!(runs > 40, "{runs}");
    let found = broken.dump().await;
    for (table, rows) in &expected {
        assert_eq!(&found[table], rows, "{table}");
    }
    // Nothing happens twice, however often it is asked for.
    broken.import(&rehearsal(&digest)).await.unwrap();
    assert_eq!(broken.dump().await, found);
    let report = broken.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    straight.close().await;
    broken.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_runs_at_once_do_the_work_once() {
    let Some(world) = World::new().await else {
        return;
    };
    let digest = workspace().write(&world.directory);
    // The database isn't made for this yet, so both also race to migrate it.
    let options = rehearsal(&digest);
    let (one, two) = tokio::join!(world.import(&options), world.import(&options));
    assert!(one.is_ok() || two.is_ok());
    // The second waits for a while, and then says why it gives up.
    for error in [one, two].into_iter().filter_map(Result::err) {
        assert!(error.to_string().contains("another import"), "{error:#}");
    }
    assert!(world.verify(0).await.unwrap().verified);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_database_takes_one_export_and_only_while_it_is_closed() {
    let Some(world) = World::new().await else {
        return;
    };
    let digest = workspace().write(&world.directory);
    let error = world.verify(0).await.unwrap_err().to_string();
    assert!(error.contains("nothing has been imported"), "{error}");

    let options = Options {
        interrupt: Some(9),
        ..real(&digest)
    };
    assert!(world.import(&options).await.is_err());
    // A rehearsal can't turn into the real move, or the other way round.
    let error = world.import(&rehearsal(&digest)).await.unwrap_err();
    assert!(error.to_string().contains("--rehearsal"), "{error}");
    // Another export of the same server, even with the same content.
    let mut other = workspace();
    other.row(
        "typing",
        "typing1",
        serde_json::json!({"channelId": "c1", "userId": "mira", "expiresAt": 1.0}),
    );
    let another = other.write(&world.directory);
    let error = world.import(&real(&another)).await.unwrap_err();
    assert!(error.to_string().contains("another export"), "{error}");

    workspace().write(&world.directory);
    let report = world.import(&real(&digest)).await.unwrap();
    assert!(report.missing.is_empty() && !report.rehearsal);
    let error = world.serve().await.err().unwrap().to_string();
    assert!(error.contains("isn't verified"), "{error}");
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");

    let server = world.serve().await.unwrap();
    // Somebody verifies it again while the server starts, so it must not go on.
    let verified = "UPDATE imports SET verified_at =";
    world.sql(&format!("{verified} NULL")).await;
    let error = aulora_backend::import::open(&server.state).await;
    let error = error.unwrap_err().to_string();
    assert!(error.contains("verified again"), "{error}");
    world.sql(&format!("{verified} 1")).await;
    assert!(aulora_backend::import::open(&server.state).await.unwrap());
    // From now on people may have written something.
    for error in [
        world.import(&real(&digest)).await.unwrap_err(),
        world.verify(0).await.unwrap_err(),
    ] {
        assert!(error.to_string().contains("has been opened"), "{error}");
    }
    // The server itself starts again as often as it likes.
    world.serve().await.unwrap();
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_database_that_a_server_has_used_is_refused() {
    let Some(world) = World::new().await else {
        return;
    };
    let digest = workspace().write(&world.directory);
    world.serve().await.unwrap();
    let error = world.import(&real(&digest)).await.unwrap_err().to_string();
    assert!(error.contains("isn't empty"), "{error}");
    assert!(error.contains("encryption_keys"), "{error}");
    assert!(error.contains("installation"), "{error}");
    assert_eq!(world.count("imports").await, 0);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rehearsal_never_becomes_the_real_server() {
    let Some(mut world) = World::new().await else {
        return;
    };
    let digest = workspace().write(&world.directory);
    // A rehearsal takes any build.
    let options = Options {
        release: Some(Release {
            version: "9.9.9".into(),
            revision: "f".repeat(40),
        }),
        ..rehearsal(&digest)
    };
    let report = world.import(&options).await.unwrap();
    assert!(report.rehearsal);
    assert!(world.verify(0).await.unwrap().verified);
    let error = world.serve().await.err().unwrap().to_string();
    assert!(error.contains("AULORA_OPEN_REHEARSAL"), "{error}");
    world.set("AULORA_OPEN_REHEARSAL", "1");
    let server = world.serve().await.unwrap();
    assert!(server.state.held().unwrap().contains("rehearsal"));
    // It runs no jobs, so it can't write to anyone.
    assert!(!aulora_backend::import::open(&server.state).await.unwrap());
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_forgotten_rehearsal_writes_to_nobody() {
    let Some(mut world) = World::new().await else {
        return;
    };
    let digest = workspace().write(&world.directory);
    // Whoever has said it already hears so before anything is written.
    world.set("AULORA_OPEN_REHEARSAL", "1");
    let error = world.import(&real(&digest)).await.unwrap_err().to_string();
    assert!(error.contains("--rehearsal is missing"), "{error}");
    assert!(world.untouched().await);

    // Whoever says it after the import has a real server, which must not start by mistake.
    world.set("AULORA_OPEN_REHEARSAL", "0");
    world.import(&real(&digest)).await.unwrap();
    assert!(world.verify(0).await.unwrap().verified);
    world.set("AULORA_OPEN_REHEARSAL", "1");
    let error = world.serve().await.err().unwrap().to_string();
    assert!(error.contains("isn't a rehearsal"), "{error}");
    assert_eq!(world.count("imports WHERE opened_at IS NOT NULL").await, 0);

    // The real one starts without it, and never stops because somebody sets it later.
    world.set("AULORA_OPEN_REHEARSAL", "0");
    let server = world.serve().await.unwrap();
    assert!(server.state.held().is_none());
    assert!(aulora_backend::import::open(&server.state).await.unwrap());
    world.set("AULORA_OPEN_REHEARSAL", "1");
    world.serve().await.unwrap();
    world.close().await;
}
