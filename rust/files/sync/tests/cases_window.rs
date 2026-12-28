//! From the moment somebody loses the original until they lose its copy: bounded,
//! whatever fails meanwhile, and nothing is sent in between once Aulora knows.

mod common;

use aulora_drive_sync::rules::sharing::{ACT_MS, LEARN_MS};
use aulora_drive_sync::{Planted, Role};
use common::*;

/// A copy that Vera may see as well, and Vera then loses the original.
async fn vera_loses_it(shared: bool) -> (World, String) {
    let (world, copy) = copied(shared, |world| {
        world
            .fake
            .allow(&world.drive_file, user("vera"), Role::Reader);
    })
    .await;
    world.fake.disallow(&world.drive_file, &user("vera"));
    // That is all right as long as nothing has shown it to Aulora.
    world.check().await;
    assert_eq!(world.fake.exposures().len(), 1);
    assert_eq!(world.fake.exposures()[0].told, None);
    (world, copy)
}

/// Nobody sees more than on the original, and each removal kept to the bound.
fn within_the_bound(world: &World) {
    assert!(world.fake.exposures().is_empty());
    let removals = world.fake.state().removals.clone();
    assert!(!removals.is_empty());
    for (who, took) in removals {
        assert!(took <= ACT_MS, "{who} saw the copy for {took} ms too long");
    }
}

both!(lost_access_ends_before_the_next_upload, |shared| {
    let (world, copy) = vera_loses_it(shared).await;
    world.save(&pdf("synthetic-A2")).await;
    world.sync().await;
    within_the_bound(&world);
    assert_eq!(world.fake.head_bytes(&copy), pdf("synthetic-A2"));
    world.check().await;
});

// The push to the copy has looked at its access and is listing its history when
// Vera loses the original. In My Drive both files are in one log, so the push itself
// is shown that before its last chunk. On a shared drive the next poll is.
both!(lost_access_ends_before_the_last_chunk, |shared| {
    let (world, copy) = copied(shared, |world| {
        world
            .fake
            .allow(&world.drive_file, user("vera"), Role::Reader);
    })
    .await;
    let file = world.drive_file.clone();
    world.when(Kind::List, Side::Before, move |fake| {
        fake.disallow(&file, &user("vera"));
    });
    world.save(&pdf("synthetic-A2")).await;
    world.run().await;
    world.sync().await;
    within_the_bound(&world);
    assert_eq!(world.fake.head_bytes(&copy), pdf("synthetic-A2"));
    world.check().await;
});

// The look fails because Drive does not answer. Nothing goes to the copy before one
// has succeeded, although the next is not due yet.
both!(nothing_is_sent_after_a_look_that_failed, |shared| {
    let (world, copy) = vera_loses_it(shared).await;
    // Once, and its five retries.
    for _ in 0..6 {
        let failed = Effect::Fail(Failure::Server);
        world.fake.fault(Kind::Permissions, 0, failed);
    }
    world.save(&pdf("synthetic-A2")).await;
    world.sync().await;
    within_the_bound(&world);
    assert_eq!(world.fake.head_bytes(&copy), pdf("synthetic-A2"));
    world.check().await;
});

// Drive's log shows nothing at all: the hourly look is what finds it.
both!(lost_access_is_found_without_the_log, |shared| {
    let (world, _) = vera_loses_it(shared).await;
    world.fake.state().logs.clear();
    world.clock.advance(LEARN_MS + 1);
    world.run().await;
    within_the_bound(&world);
    world.check().await;
});

both!(lost_access_ends_after_a_death_at_any_step, |shared| {
    let steps = [
        ("commit a changes page", 0),
        ("claim the link", 0),
        ("look at the copy's access", 0),
        ("answer list permissions", 0),
        ("answer list permissions", 1),
        ("go on with the copy's access", 0),
        ("call end access", 0),
        ("answer end access", 0),
        ("record ended access", 0),
        ("record the copy's access", 0),
    ];
    for (step, nth) in steps {
        let (mut world, _) = vera_loses_it(shared).await;
        world.engine.poll().await.unwrap();
        assert!(world.die_at(step, nth).await, "never at {step}");
        world.run().await;
        within_the_bound(&world);
        assert!(delivered(&world).await, "after death at {step}");
        world.check().await;
    }
});

both!(
    a_refused_removal_holds_the_copy_back_until_it_is_done,
    |shared| {
        let (world, copy) = vera_loses_it(shared).await;
        let vera = "vera@example.test".to_owned();
        world.fake.state().kept.insert(vera);
        assert!(!reaches_copy(&world, &copy, "synthetic-A2").await);
        assert_eq!(world.fake.exposures().len(), 1, "Drive keeps it");
        assert!(!delivered(&world).await);
        assert_eq!(world.base.inboxes.of("mira", "access").len(), 1);
        world.check().await;
        world.fake.state().kept.clear();
        world.clock.advance(LEARN_MS + 1);
        world.run().await;
        assert!(world.fake.exposures().is_empty());
        assert_eq!(world.fake.head_bytes(&copy), pdf("synthetic-A2"));
        world.check().await;
    }
);

// Drive ends both at the same moment, whether or not a worker runs.
both!(an_expiry_leaves_no_window_at_all, |shared| {
    let end = START + 3 * 60 * MINUTE;
    let (world, copy) = copied(shared, |world| {
        let until = rfc3339(end);
        world
            .fake
            .allow_until(&world.drive_file, user("vera"), Role::Reader, Some(&until));
    })
    .await;
    // Brought forward in Drive: that is a change like any other.
    let sooner = rfc3339(end - 60 * MINUTE);
    world
        .fake
        .allow_until(&world.drive_file, user("vera"), Role::Reader, Some(&sooner));
    assert_eq!(world.fake.exposures().len(), 1);
    world.sync().await;
    within_the_bound(&world);
    world.clock.advance(4 * 60 * MINUTE);
    assert!(world.fake.exposures().is_empty(), "with no worker at all");
    assert!(reaches_copy(&world, &copy, "synthetic-A2").await);
    assert!(world.fake.seen_by(&copy).is_empty());
    world.check().await;
});

// One worker has listed the original's permissions when Vera loses hers, and
// another one is shown that before the first has written down what it found.
both!(
    a_look_that_is_out_of_date_is_followed_by_another,
    |shared| {
        let (world, _) = copied(shared, |world| {
            world
                .fake
                .allow(&world.drive_file, user("vera"), Role::Reader);
        })
        .await;
        world.fake.state().one_worker = false;
        world.clock.advance(LEARN_MS + 1);
        world.engine.schedule().await.unwrap();
        let (first, held) = world.held("answer list permissions", 0).await;
        let start = world.clock.now();
        let look = async { first.run_next("worker-a").await.unwrap() };
        let news = async {
            held.reached().await;
            world.fake.disallow(&world.drive_file, &user("vera"));
            world.engine.poll().await.unwrap();
            while world.engine.run_next("worker-b").await.unwrap().is_some() {}
            held.release();
        };
        tokio::join!(look, news);
        assert_eq!(world.fake.exposures().len(), 1, "the listing had her");
        world.run().await;
        assert!(world.clock.now() - start < LEARN_MS, "not in an hour");
        within_the_bound(&world);
        world.check().await;
    }
);

#[tokio::test]
async fn catches_content_sent_before_access_is_settled() {
    let shape = Shape {
        bug: Some(Planted::SendBeforeAccess),
        ..Shape::default()
    };
    let world = World::shaped(Base::new().await, shape).await;
    let file = world.drive_file.clone();
    world.fake.allow(&file, user("vera"), Role::Reader);
    world.fake.edit(&file, &pdf("synthetic-B"));
    world.save(&pdf("synthetic-A")).await;
    world.sync().await;
    world.when(Kind::List, Side::Before, move |fake| {
        fake.disallow(&file, &user("vera"));
    });
    world.save(&pdf("synthetic-A2")).await;
    world.run().await;
    let judged = check::invariants(&world).await;
    let why = judged.expect_err("the bug went unseen");
    assert!(why.contains("content sent to a copy"), "{why}");
}
