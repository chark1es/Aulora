use aulora_protocol::{Reply, Send};
use aulora_server::{Session, migrate, page, send};
use sqlx::PgPool;

#[tokio::test]
async fn private_stream() -> anyhow::Result<()> {
    let Ok(url) = std::env::var("M0B_TEST_DATABASE_URL") else {
        return Ok(());
    };
    let admin = PgPool::connect(&url).await?;
    let schema = format!("test_{:032x}", rand::random::<u128>());
    // Only the locally generated hexadecimal identifier is interpolated.
    sqlx::query(&format!("CREATE SCHEMA {schema}"))
        .execute(&admin)
        .await?;
    let options = url
        .parse::<sqlx::postgres::PgConnectOptions>()?
        .options([("search_path", schema.as_str())]);
    let db = PgPool::connect_with(options).await?;
    exercise(&db).await?;
    db.close().await;
    sqlx::query(&format!("DROP SCHEMA {schema} CASCADE"))
        .execute(&admin)
        .await?;
    Ok(())
}

async fn exercise(db: &PgPool) -> anyhow::Result<()> {
    migrate(db).await?;
    assert!(Session::authenticate(db, "unknown").await?.is_none());
    let user = Session::authenticate(db, "fixture-mira").await?.unwrap();
    let observer = Session::authenticate(db, "fixture-observer")
        .await?
        .unwrap();
    let mut cmd = Send {
        id: "test".into(),
        body: "hello".into(),
        epoch: user.epoch,
    };
    denied(db, &observer, &cmd).await?;
    let (one, two) = tokio::try_join!(send(db, &user, &cmd), send(db, &user, &cmd))?;
    assert_eq!(one, two);
    assert_eq!(
        one,
        Reply::Ack {
            id: "test".into(),
            seq: 1
        }
    );
    denied(db, &observer, &cmd).await?;
    reject_changes(db, &user, &mut cmd).await?;
    replay(db, &user, cmd).await
}

async fn reject_changes(db: &PgPool, user: &Session, cmd: &mut Send) -> anyhow::Result<()> {
    cmd.body = "changed".into();
    assert!(matches!(send(db, user, cmd).await?, Reply::Conflict { .. }));
    cmd.epoch -= 1;
    assert!(matches!(send(db, user, cmd).await?, Reply::Expired { .. }));
    cmd.body = "   ".into();
    assert_eq!(send(db, user, cmd).await?, Reply::Invalid);
    Ok(())
}

async fn replay(db: &PgPool, user: &Session, mut cmd: Send) -> anyhow::Result<()> {
    assert!(matches!(
        &page(db, user, Some(0)).await?[..],
        [Reply::Event(_)]
    ));
    assert!(page(db, user, Some(1)).await?.is_empty());
    sqlx::query("DELETE FROM events WHERE seq=1")
        .execute(db)
        .await?;
    assert!(matches!(
        &page(db, user, Some(0)).await?[..],
        [Reply::Snapshot { head: 1, .. }]
    ));
    sqlx::query("DELETE FROM grants WHERE member='mira'")
        .execute(db)
        .await?;
    cmd.body = "hello".into();
    cmd.epoch = user.epoch;
    denied(db, user, &cmd).await?;
    Ok(())
}

async fn denied(db: &PgPool, user: &Session, cmd: &Send) -> anyhow::Result<()> {
    assert_eq!(page(db, user, None).await?, [Reply::Denied]);
    assert_eq!(page(db, user, Some(0)).await?, [Reply::Denied]);
    assert_eq!(send(db, user, cmd).await?, Reply::Denied);
    Ok(())
}
