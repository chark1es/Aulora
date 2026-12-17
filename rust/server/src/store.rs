use crate::Session;
use aulora_protocol::{Reply, Row, Send};
use sqlx::{Error, PgConnection, PgPool};
use std::time::Duration;

pub async fn send(pool: &PgPool, user: &Session, cmd: &Send) -> Result<Reply, Error> {
    if !cmd.valid() {
        return Ok(Reply::Invalid);
    }
    for attempt in 0..3 {
        match write(pool, user, cmd).await {
            Err(Error::Database(e))
                if matches!(e.code().as_deref(), Some("40001" | "40P01")) && attempt < 2 =>
            {
                tokio::time::sleep(Duration::from_millis(rand::random_range(5..50))).await;
            }
            result => return result,
        }
    }
    unreachable!()
}

async fn write(pool: &PgPool, user: &Session, cmd: &Send) -> Result<Reply, Error> {
    let mut tx = pool.begin().await?;
    let id = cmd.id.clone();
    let (epoch, body, previous) = sqlx::query_as::<_, (i64, String, Option<i64>)>(
        "INSERT INTO receipts(author,operation,epoch,body) VALUES ($1,$2,$3,$4)
         ON CONFLICT (author,operation) DO UPDATE SET operation=excluded.operation
         RETURNING epoch,body,seq",
    )
    .bind(&user.author)
    .bind(&id)
    .bind(cmd.epoch)
    .bind(&cmd.body)
    .fetch_one(&mut *tx)
    .await?;
    if !user.allowed(&mut tx, true).await? {
        return Ok(Reply::Denied);
    }
    if body != cmd.body || epoch != cmd.epoch {
        return Ok(Reply::Conflict { id });
    }
    if let Some(seq) = previous {
        return Ok(Reply::Ack { id, seq });
    }
    if cmd.epoch != user.epoch {
        return Ok(Reply::Expired { id });
    }
    let seq = append(&mut tx, user, cmd).await?;
    tx.commit().await?;
    if std::env::var_os("M0B_MEASURE").is_some() {
        eprintln!("commit,{id},{seq}");
    }
    Ok(Reply::Ack { id, seq })
}

async fn append(db: &mut PgConnection, user: &Session, cmd: &Send) -> Result<i64, Error> {
    let seq = sqlx::query_scalar::<_, i64>(
        "UPDATE streams SET head=head+1 WHERE channel='design' RETURNING head",
    )
    .fetch_one(&mut *db)
    .await?;
    sqlx::query("INSERT INTO messages VALUES ($1,$2,$3,$4)")
        .bind(seq)
        .bind(&user.author)
        .bind(&cmd.id)
        .bind(&cmd.body)
        .execute(&mut *db)
        .await?;
    sqlx::query("INSERT INTO events VALUES ($1)")
        .bind(seq)
        .execute(&mut *db)
        .await?;
    sqlx::query("UPDATE receipts SET seq=$3 WHERE author=$1 AND operation=$2")
        .bind(&user.author)
        .bind(&cmd.id)
        .bind(seq)
        .execute(&mut *db)
        .await?;
    sqlx::query("NOTIFY design").execute(db).await?;
    Ok(seq)
}

type Record = (i64, String, String, String);
fn row((seq, author, id, body): Record) -> Row {
    Row {
        seq,
        author,
        id,
        body,
    }
}

// None requests a fresh tail. A pruned or discontinuous event log also resets it.
pub async fn page(pool: &PgPool, user: &Session, cursor: Option<i64>) -> Result<Vec<Reply>, Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    if !user.allowed(&mut tx, false).await? {
        return Ok(vec![Reply::Denied]);
    }
    let head = sqlx::query_scalar::<_, i64>("SELECT head FROM streams WHERE channel='design'")
        .fetch_one(&mut *tx)
        .await?;
    if let Some(after) = cursor.filter(|n| (0..=head).contains(n)) {
        let rows = sqlx::query_as::<_, Record>(
            "SELECT seq,author,operation,body FROM events JOIN messages USING(seq)
             WHERE seq>$1 ORDER BY seq LIMIT 100",
        )
        .bind(after)
        .fetch_all(&mut *tx)
        .await?;
        if rows.len() as i64 == (head - after).min(100)
            && rows
                .iter()
                .enumerate()
                .all(|(i, r)| r.0 == after + i as i64 + 1)
        {
            return Ok(rows.into_iter().map(row).map(Reply::Event).collect());
        }
    }
    let tail = sqlx::query_as::<_, Record>(
        "SELECT seq,author,operation,body FROM messages ORDER BY seq DESC LIMIT 100",
    )
    .fetch_all(&mut *tx)
    .await?;
    Ok(vec![Reply::Snapshot {
        head,
        rows: tail.into_iter().rev().map(row).collect(),
    }])
}

// Check durable history, including rows outside the snapshot and receipt horizon.
pub async fn check(pool: &PgPool, user: &Session, cmd: Send) -> Result<Reply, Error> {
    if !cmd.valid() {
        return Ok(Reply::Invalid);
    }
    let mut tx = pool.begin().await?;
    if !user.allowed(&mut tx, true).await? {
        return Ok(Reply::Denied);
    }
    let id = cmd.id;
    let found = sqlx::query_as::<_, (i64, String)>(
        "SELECT seq,body FROM messages WHERE author=$1 AND operation=$2",
    )
    .bind(&user.author)
    .bind(&id)
    .fetch_optional(&mut *tx)
    .await?;
    Ok(match found {
        None => Reply::Absent { id },
        Some((seq, body)) if body == cmd.body => Reply::Ack { id, seq },
        Some(_) => Reply::Conflict { id },
    })
}
