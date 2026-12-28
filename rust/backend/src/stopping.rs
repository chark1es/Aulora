//! The end of a program. Whoever stops or updates Aulora waits for it, so each thing that it
//! waits for has a limit. Together they are shorter than the `stop_grace_period` of
//! `deploy/compose.yaml`, after which Docker ends the server in the middle of whatever it does.
use sqlx::{Connection as _, PgConnection, PgPool};
use std::{io, time::Duration};
use tokio::time::{sleep, timeout};

/// For requests that have begun, such as a large file on its way to somebody.
pub const REQUESTS: Duration = Duration::from_secs(12);
/// For statements. Nearly all of them take milliseconds.
pub const STATEMENTS: Duration = Duration::from_secs(8);
/// For work in threads of its own, such as reading a document.
pub const THREADS: Duration = Duration::from_secs(3);
/// For the last word of the program that makes backups, which Docker gives less time.
pub(crate) const LAST_WORD: Duration = Duration::from_secs(5);
/// For the question what is still going on.
const LOOK: Duration = Duration::from_secs(2);

/// Runs a server that ends by itself once all of its requests have ended. After `stopping`
/// they have only so much time.
pub async fn serve(
    serving: impl Future<Output = io::Result<()>>,
    stopping: impl Future<Output = ()>,
    patience: Duration,
) -> io::Result<()> {
    let late = async {
        stopping.await;
        sleep(patience).await;
    };
    tokio::select! {
        result = serving => result,
        () = late => {
            eprintln!(
                "stopping: some requests hadn't ended after {} seconds, and are cut off",
                patience.as_secs()
            );
            Ok(())
        }
    }
}

/// Closes a pool, and says whether everything came back to it.
///
/// Take this instead of `PgPool::close`, which waits for every connection that is out, for as
/// long as it takes. One that a slow statement or a forgotten variable holds would keep the
/// program from ending.
pub async fn close(pool: &PgPool) -> bool {
    close_within(pool, STATEMENTS).await
}

/// The same with another limit.
pub async fn close_within(pool: &PgPool, patience: Duration) -> bool {
    if timeout(patience, pool.close()).await.is_ok() {
        return true;
    }
    let out = (pool.size() as usize).saturating_sub(pool.num_idle());
    eprintln!(
        "stopping: {out} connections to the database were still in use after {} seconds, and are \
         cut off",
        patience.as_secs()
    );
    // Those that do nothing at the moment aren't named here.
    for (state, seconds, statement) in under_way(pool).await {
        eprintln!("stopping: {state} for {seconds} seconds: {statement}");
    }
    false
}

/// What the database still does for this role. The texts are those of our code: what a person
/// wrote is never in them. Only the operator's programs set a password in one.
async fn under_way(pool: &PgPool) -> Vec<(String, i64, String)> {
    let options = pool.connect_options();
    let look = async {
        let mut db = PgConnection::connect_with(&options).await?;
        sqlx::query_as(
            "SELECT state, greatest(extract(epoch FROM now() - state_change), 0)::bigint,
                CASE WHEN query ILIKE '%password%' THEN 'a statement with a password'
                    ELSE left(regexp_replace(query, '\\s+', ' ', 'g'), 120) END
             FROM pg_stat_activity WHERE datname = current_database() AND usename = current_user
             AND pid <> pg_backend_pid() AND state <> 'idle' ORDER BY state_change LIMIT 10",
        )
        .fetch_all(&mut db)
        .await
    };
    match timeout(LOOK, look).await {
        Ok(Ok(found)) => found,
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{modules, support::server};
    use std::time::Instant;

    const SHORT: Duration = Duration::from_millis(300);

    #[tokio::test]
    async fn a_request_that_never_ends_is_cut_off() {
        let begun = Instant::now();
        let ends = async { sleep(SHORT / 3).await };
        serve(std::future::pending(), ends, SHORT).await.unwrap();
        assert!(begun.elapsed() >= SHORT);
        // Without one it ends at once, and as long as nobody stops it, it goes on.
        let done = serve(async { Ok(()) }, async {}, Duration::MAX);
        timeout(SHORT, done).await.unwrap().unwrap();
        let goes_on = serve(std::future::pending(), std::future::pending(), SHORT);
        assert!(timeout(SHORT * 2, goes_on).await.is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_connection_that_stays_out_doesnt_keep_the_program() {
        let Some(server) = server(modules()).await else {
            return;
        };
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(4)
            .connect_with((*server.state.pool().connect_options()).clone())
            .await
            .unwrap();
        let idle = pool.acquire().await.unwrap();
        let mut held = pool.begin().await.unwrap();
        drop(idle);
        let asleep = tokio::spawn({
            let pool = pool.clone();
            async move { sqlx::query("SELECT pg_sleep(30)").execute(&pool).await }
        });
        for _ in 0..200 {
            let busy = under_way(&pool).await;
            if busy.iter().any(|(.., text)| text.contains("pg_sleep")) {
                break;
            }
            sleep(Duration::from_millis(25)).await;
        }
        let begun = Instant::now();
        assert!(!close_within(&pool, SHORT).await);
        assert!(begun.elapsed() < Duration::from_secs(10));
        let busy = under_way(&pool).await;
        let named = |word: &str| {
            busy.iter()
                .any(|(state, _, text)| text.contains(word) || state.contains(word))
        };
        assert!(
            named("pg_sleep") && named("idle in transaction"),
            "{busy:?}"
        );
        // Whoever has one can still use it, and nobody gets another.
        sqlx::query("SELECT 1").execute(&mut *held).await.unwrap();
        assert!(pool.acquire().await.is_err());
        drop(held);
        asleep.abort();
        // The usual end: the server's own listener gives its connection back.
        server.close().await;
    }

    #[test]
    fn docker_waits_longer_than_a_program_needs() {
        /// Of one service. Without its own it is Docker's.
        fn grace(file: &str, service: &str) -> Duration {
            let begin = format!("\n  {service}:\n");
            let (_, own) = file.split_once(&begin).expect(service);
            let own = own
                .lines()
                .take_while(|line| line.is_empty() || line.starts_with("    "));
            let own = own.filter_map(|line| line.trim().strip_prefix("stop_grace_period: "));
            let seconds = own.map(|time| time.trim_end_matches('s').parse().unwrap());
            Duration::from_secs(seconds.last().unwrap_or(10))
        }
        for file in [
            include_str!("../../deploy/compose.yaml"),
            include_str!("../../deploy/compose.coolify.yaml"),
        ] {
            let server = grace(file, "server");
            assert!(
                server > REQUESTS + STATEMENTS + LOOK + THREADS,
                "{server:?}"
            );
            let backup = grace(file, "backup");
            assert!(backup > LAST_WORD + THREADS, "{backup:?}");
        }
    }
}
