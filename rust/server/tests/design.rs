use aulora_protocol::{Reply, Send};
use aulora_server::{Session, check, migrate, page, send};
use sqlx::{AssertSqlSafe, PgPool};

#[tokio::test]
async fn private_stream() -> anyhow::Result<()> {
    let Ok(url) = std::env::var("M0B_TEST_DATABASE_URL") else {
        return Ok(());
    };
    let admin = PgPool::connect(&url).await?;
    let schema = format!("test_{:032x}", rand::random::<u128>());
    // Only the locally generated hexadecimal identifier is interpolated.
    sqlx::query(AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin)
        .await?;
    let options = url
        .parse::<sqlx::postgres::PgConnectOptions>()?
        .options([("search_path", schema.as_str())]);
    let db = PgPool::connect_with(options).await?;
    exercise(&db).await?;
    db.close().await;
    sqlx::query(AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
        .execute(&admin)
        .await?;
    Ok(())
}

async fn exercise(db: &PgPool) -> anyhow::Result<()> {
    migrate(db).await?;
    assert!(Session::authenticate(db, "unknown").await?.is_err());
    sqlx::raw_sql(include_str!("../../m0b/seed.sql"))
        .execute(db)
        .await?;
    let token = session(db, "mira").await?;
    let user = Session::authenticate(db, &token).await?.unwrap();
    let observer = Session::authenticate(db, &session(db, "observer").await?)
        .await?
        .unwrap();
    cancellation(db, &user).await?;
    renewal(db).await?;
    session_changes(db).await?;
    natural_expiry(db).await?;
    subscribers(db, &user).await?;
    roll_epoch(db, user, observer, &token).await
}

async fn roll_epoch(
    db: &PgPool,
    user: Session,
    observer: Session,
    token: &str,
) -> anyhow::Result<()> {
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
    sqlx::query("UPDATE sessions SET expires=expires-interval '1 hour' WHERE member='mira'")
        .execute(db)
        .await?;
    let user = Session::authenticate(db, token).await?.unwrap();
    assert_ne!(user.epoch, cmd.epoch);
    assert_eq!(send(db, &user, &cmd).await?, one);
    assert_eq!(check(db, &user, cmd.clone()).await?, one);
    reject_changes(db, &user, &mut cmd).await?;
    replay(db, &user, cmd).await
}

async fn reject_changes(db: &PgPool, user: &Session, cmd: &mut Send) -> anyhow::Result<()> {
    cmd.body = "changed".into();
    assert!(matches!(send(db, user, cmd).await?, Reply::Conflict { .. }));
    cmd.id = "never-sent".into();
    assert!(matches!(
        check(db, user, cmd.clone()).await?,
        Reply::Absent { .. }
    ));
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
    sqlx::query("CALL revoke_access('mira','grant')")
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

async fn session(db: &PgPool, member: &str) -> anyhow::Result<String> {
    use sha2::{Digest, Sha256};
    let token = format!("{:064x}", rand::random::<u128>());
    sqlx::query("INSERT INTO sessions(token_hash,member) VALUES ($1,$2)")
        .bind(Sha256::digest(&token).to_vec())
        .bind(member)
        .execute(db)
        .await?;
    Ok(token)
}

async fn subscribers(db: &PgPool, user: &Session) -> anyhow::Result<()> {
    // Hold a delivery open as if its socket were stalled. More peers than
    // pool slots must still be able to authorize and finish their writes.
    let slow = user.begin_delivery(db).await?.unwrap();
    let mut peers = tokio::task::JoinSet::new();
    for _ in 0..32 {
        let db = db.clone();
        let user = user.clone();
        peers.spawn(async move {
            let id = user.begin_delivery(&db).await?.unwrap();
            id.finish().await
        });
    }
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while let Some(done) = peers.join_next().await {
            done.unwrap().unwrap();
        }
    })
    .await?;
    stalled_write(db, user, slow).await?;
    leaked_write(db, user).await?;
    busy_channel(db, user).await
}

async fn stalled_write(
    db: &PgPool,
    user: &Session,
    slow: aulora_server::Delivery,
) -> anyhow::Result<()> {
    let pool = db.clone();
    let revoke = tokio::spawn(async move {
        sqlx::query("CALL revoke_access('mira','grant')")
            .execute(&pool)
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        while let Some(guard) = user.begin_delivery(db).await.unwrap() {
            guard.finish().await.unwrap();
        }
    })
    .await?;
    assert!(!revoke.is_finished());
    slow.finish().await?;
    revoke.await??;
    assert!(user.begin_delivery(db).await?.is_none());
    assert_eq!(page(db, user, None).await?, [Reply::Denied]);
    sqlx::query("UPDATE grants SET revoked_at=NULL WHERE member='mira'")
        .execute(db)
        .await?;
    Ok(())
}

async fn leaked_write(db: &PgPool, user: &Session) -> anyhow::Result<()> {
    let lost = user.begin_delivery(db).await?.unwrap();
    std::mem::forget(lost);
    let start = std::time::Instant::now();
    sqlx::query("CALL revoke_access('mira','member')")
        .execute(db)
        .await?;
    assert!(start.elapsed().as_secs_f32() >= 4.5);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM deliveries")
            .fetch_one(db)
            .await?,
        0
    );
    assert!(user.begin_delivery(db).await?.is_none());
    sqlx::query("UPDATE members SET revoked_at=NULL WHERE name='mira'")
        .execute(db)
        .await?;
    Ok(())
}

async fn busy_channel(db: &PgPool, user: &Session) -> anyhow::Result<()> {
    let mut peers = tokio::task::JoinSet::new();
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(17));
    for _ in 0..16 {
        let (db, user, barrier) = (db.clone(), user.clone(), barrier.clone());
        peers.spawn(async move {
            let first = user.begin_delivery(&db).await.unwrap().unwrap();
            barrier.wait().await;
            first.finish().await.unwrap();
            while let Some(guard) = user.begin_delivery(&db).await.unwrap() {
                guard.finish().await.unwrap();
            }
        });
    }
    barrier.wait().await;
    let hash =
        sqlx::query_scalar::<_, Vec<u8>>("SELECT token_hash FROM sessions WHERE member='mira'")
            .fetch_one(db)
            .await?;
    // Force one lock timeout while the other peers continue authorizing.
    let mut held = db.begin().await?;
    assert!(user.allowed(&mut held, true).await?);
    let release = async {
        tokio::time::sleep(std::time::Duration::from_millis(2250)).await;
        held.commit().await
    };
    let revoke = sqlx::query("CALL revoke_access('mira','session',$1)")
        .bind(hash)
        .execute(db);
    tokio::time::timeout(std::time::Duration::from_secs(7), async {
        tokio::try_join!(release, revoke)
    })
    .await??;
    while let Some(done) = peers.join_next().await {
        done?;
    }
    assert!(user.begin_delivery(db).await?.is_none());
    sqlx::query("UPDATE sessions SET revoked_at=NULL WHERE member='mira'")
        .execute(db)
        .await?;
    Ok(())
}

async fn cancellation(db: &PgPool, user: &Session) -> anyhow::Result<()> {
    use tokio::{
        io::AsyncWriteExt,
        net::{TcpListener, TcpStream},
    };
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let mut socket = TcpStream::connect(listener.local_addr()?).await?;
    let (_unread, _) = listener.accept().await?;
    let guard = user.begin_delivery(db).await?.unwrap();
    let until = sqlx::query_scalar::<_, i64>(
        "SELECT floor(extract(epoch FROM lease_until)*1000000)::bigint FROM deliveries",
    )
    .fetch_one(db)
    .await?;
    // The peer stays connected without reading. Fill the kernel buffers.
    let mut written = 0;
    let start = std::time::Instant::now();
    let error = guard
        .write::<()>(async {
            let bytes = [0; 16384];
            loop {
                socket.write_all(&bytes).await?;
                written += bytes.len();
            }
        })
        .await
        .unwrap_err();
    assert!(
        error.is::<tokio::time::error::Elapsed>()
            || error.to_string() == "delivery deadline elapsed"
    );
    assert!(start.elapsed().as_millis() >= 1500);
    assert!(written > 0);
    assert!(
        sqlx::query_scalar::<_, bool>(
            "SELECT extract(epoch FROM clock_timestamp())*1000000 < $1::bigint
         AND NOT EXISTS (SELECT FROM deliveries)"
        )
        .bind(until)
        .fetch_one(db)
        .await?
    );
    Ok(())
}

async fn renewal(db: &PgPool) -> anyhow::Result<()> {
    let token = session(db, "theo").await?;
    let user = Session::authenticate(db, &token).await?.unwrap();
    let earlier = user.begin_delivery(db).await?.unwrap();
    // Neither the renewal nor a fresh admission should wait for this lease.
    let later = tokio::time::timeout(std::time::Duration::from_secs(1), async {
        sqlx::query("UPDATE sessions SET expires=expires+interval '1 day' WHERE member='theo'")
            .execute(db)
            .await?;
        let renewed = Session::authenticate(db, &token).await?.unwrap();
        assert!(renewed.epoch > user.epoch);
        renewed.begin_delivery(db).await
    })
    .await??
    .unwrap();
    earlier.finish().await?;
    later.finish().await?;
    sqlx::query("DELETE FROM sessions WHERE member='theo'")
        .execute(db)
        .await?;
    Ok(())
}

async fn session_changes(db: &PgPool) -> anyhow::Result<()> {
    for change in [
        "UPDATE sessions SET expires=clock_timestamp() WHERE member='theo'",
        "DELETE FROM sessions WHERE member='theo'",
    ] {
        let token = session(db, "theo").await?;
        let user = Session::authenticate(db, &token).await?.unwrap();
        let lost = user.begin_delivery(db).await?.unwrap();
        sqlx::query("UPDATE deliveries SET lease_until=clock_timestamp()-interval '1 second'")
            .execute(db)
            .await?;
        let live = user.begin_delivery(db).await?.unwrap();
        let pool = db.clone();
        let pending = tokio::spawn(async move { sqlx::query(change).execute(&pool).await });
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(!pending.is_finished());
        live.finish().await?;
        tokio::time::timeout(std::time::Duration::from_secs(1), pending).await???;
        assert!(user.begin_delivery(db).await?.is_none());
        assert!(Session::authenticate(db, &token).await?.is_err());
        assert!(
            sqlx::query_scalar::<_, bool>("SELECT NOT EXISTS (SELECT FROM deliveries)")
                .fetch_one(db)
                .await?
        );
        drop(lost);
    }
    Ok(())
}

async fn natural_expiry(db: &PgPool) -> anyhow::Result<()> {
    let token = session(db, "theo").await?;
    sqlx::query("UPDATE sessions SET expires=clock_timestamp()+interval '500 milliseconds' WHERE member='theo'")
        .execute(db).await?;
    let user = Session::authenticate(db, &token).await?.unwrap();
    let live = user.begin_delivery(db).await?.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(550)).await;
    let mut attempted = false;
    assert!(
        live.write(async {
            attempted = true;
            Ok(())
        })
        .await
        .is_err()
    );
    assert!(!attempted);
    assert!(user.begin_delivery(db).await?.is_none());
    Ok(())
}
