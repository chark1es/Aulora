//! What the packages for chat, notifications and meetings build on.
use crate::world::{MINUTE, SECOND, World, code, enter, id, settings};
use aulora_api::{Code, Id, calls::*};
use aulora_backend::{CallInfo, CallMoment, CallWatch, Ctx, Error, Module, Result};
use sqlx::PgConnection;

/// Notes every moment in a table, and follows a few switches there.
struct Notes;

impl Notes {
    async fn is_set(db: &mut PgConnection, name: &str) -> Result<bool> {
        let set = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM switches WHERE name = $1)");
        Ok(set.bind(name).fetch_one(db).await?)
    }
}

fn names(ids: &[Id]) -> String {
    let ids: Vec<&str> = ids.iter().map(Id::as_str).collect();
    ids.join(",")
}

impl CallWatch for Notes {
    async fn moment(ctx: &mut Ctx, call: &CallInfo, moment: &CallMoment) -> Result<()> {
        if Self::is_set(ctx.db(), "broken").await? {
            return Err(Error::conflict("Not now."));
        }
        let text = match moment {
            CallMoment::Started => "started".into(),
            CallMoment::Ringing(people) => format!("ringing {}", names(people)),
            CallMoment::RingStopped(people) => format!("quiet {}", names(people)),
            CallMoment::Joined(user) => format!("joined {user}"),
            CallMoment::Left(user) => format!("left {user}"),
            CallMoment::Ended { because, missed } => {
                format!("ended {because:?} {}", names(missed))
            }
        };
        sqlx::query("INSERT INTO moments (call, what) VALUES ($1, $2)")
            .bind(call.id.as_str())
            .bind(text)
            .execute(ctx.db())
            .await?;
        Ok(())
    }

    async fn admit(db: &mut PgConnection, _: &CallInfo, user: &Id, _: i64) -> Result<()> {
        match Self::is_set(db, &format!("no {user}")).await? {
            true => Err(Error::denied()),
            false => Ok(()),
        }
    }

    async fn holds_open(db: &mut PgConnection, _: &CallInfo, _: i64) -> Result<bool> {
        Self::is_set(db, "open").await
    }
}

async fn watched() -> Option<World> {
    let notes = || {
        let tables = "CREATE TABLE moments (at bigserial PRIMARY KEY, call text, what text);
            CREATE TABLE switches (name text PRIMARY KEY);";
        let module = Module::new().migration(90_700, "notes", tables);
        vec![module.watch_calls::<Notes>()]
    };
    World::with(notes, settings).await
}

async fn moments(world: &World) -> Vec<String> {
    sqlx::query_scalar(
        "WITH gone AS (DELETE FROM moments RETURNING at, what) SELECT what FROM gone ORDER BY at",
    )
    .fetch_all(world.state().pool())
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn others_hear_of_each_moment_once() {
    let Some(world) = watched().await else {
        return;
    };
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let (sam, phone) = (world.person("sam").await, world.person("theo").await);
    let (call, _) = world.start(&mira, "group").await;
    let expected = ["started", "joined mira", "ringing sam,theo"];
    assert_eq!(moments(&world).await, expected);
    world.join(&theo, &call.id).await;
    assert_eq!(moments(&world).await, ["joined theo", "quiet sam,theo"]);
    // Another device of the same person isn't another person.
    let take = JoinCall {
        takeover: true,
        ..enter(&phone, &call.id)
    };
    world.run(&phone, &take).await.unwrap();
    assert!(moments(&world).await.is_empty());
    let decline = DeclineCall {
        call: call.id.clone(),
    };
    world.run(&sam, &decline).await.unwrap();
    let end = EndCall {
        call: call.id.clone(),
    };
    world.run(&mira, &end).await.unwrap();
    // Sam was rung and never came.
    let expected = ["left mira", "left theo", "ended Finished sam"];
    assert_eq!(moments(&world).await, expected);

    let (call, _) = world.start(&mira, "group").await;
    moments(&world).await;
    let decline = DeclineCall { call: call.id };
    world.run(&sam, &decline).await.unwrap();
    assert_eq!(moments(&world).await, ["quiet sam"]);
    world.server.advance(RING_MS);
    world.jobs().await;
    // Whoever declined didn't miss it.
    let expected = ["left mira", "quiet theo", "ended Unanswered theo"];
    assert_eq!(moments(&world).await, expected);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_watch_can_refuse_hold_open_and_undo() {
    let Some(world) = watched().await else {
        return;
    };
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    world
        .sql("INSERT INTO switches VALUES ('open'), ('no theo')")
        .await;
    let (call, _, _) = world.arrive(&mira, "voice").await;
    let refused = world.run(&theo, &enter(&theo, &call)).await;
    assert_eq!(code(refused), Code::Denied);
    world.pass(20 * MINUTE).await;
    let seen = world.see(&mira, &call).await;
    assert_eq!(
        (seen.status, seen.alone_deadline),
        (CallStatus::Active, None)
    );
    // The meeting is over, so the usual wait begins.
    world.sql("DELETE FROM switches").await;
    world.pass(MINUTE).await;
    assert!(world.see(&mira, &call).await.alone_deadline.is_some());
    // Someone who is refused later is put out.
    let (_, _, token) = world.arrive(&theo, "voice").await;
    world.sql("INSERT INTO switches VALUES ('no theo')").await;
    world.pass(30 * SECOND).await;
    assert_eq!(world.see(&mira, &call).await.participants.len(), 1);
    assert!(!world.livekit.connect(&token));

    world.sql("INSERT INTO switches VALUES ('broken')").await;
    let end = EndCall { call: call.clone() };
    assert_eq!(code(world.run(&mira, &end).await), Code::Conflict);
    let seen = world.see(&mira, &call).await;
    assert_eq!(seen.status, CallStatus::Active);
    assert_eq!(seen.initiator, id("mira"));
    world.close().await;
}
