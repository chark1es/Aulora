use sqlx::PgPool;
use std::{fs::File, io::Write, sync::LazyLock};
use tokio::time::{Duration, Instant};

pub(super) static INSTANCE: LazyLock<String> =
    LazyLock::new(|| format!("{:032x}", rand::random::<u128>()));

// Hold the exclusive local slot until process exit. A different slot might
// still be writing, even if its database connection has disappeared.
pub async fn reclaim(pool: &PgPool) -> anyhow::Result<File> {
    let path = std::env::current_exe()?.with_extension("instance");
    let mut slot = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    slot.try_lock()?;
    let previous = std::io::read_to_string(&slot)?;
    sqlx::query("DELETE FROM deliveries WHERE instance_id=$1 OR lease_until <= clock_timestamp()")
        .bind(previous)
        .execute(pool)
        .await?;
    use std::io::Seek;
    slot.rewind()?;
    slot.set_len(0)?;
    slot.write_all(INSTANCE.as_bytes())?;
    slot.sync_all()?;
    Ok(slot)
}

pub struct Delivery {
    pub(super) id: i64,
    pub(super) pool: PgPool,
    pub(super) deadline: Instant,
}

impl Delivery {
    pub async fn write<T>(
        self,
        write: impl Future<Output = anyhow::Result<T>>,
    ) -> anyhow::Result<T> {
        let result = self.write_before_deadline(write).await;
        self.finish().await?;
        result
    }

    async fn write_before_deadline<T>(
        &self,
        write: impl Future<Output = anyhow::Result<T>>,
    ) -> anyhow::Result<T> {
        // timeout_at alone polls the inner future first, even after expiry.
        let mut write = std::pin::pin!(write);
        tokio::time::timeout_at(
            self.deadline,
            std::future::poll_fn(|cx| {
                if Instant::now() >= self.deadline {
                    return std::task::Poll::Ready(Err(anyhow::anyhow!(
                        "delivery deadline elapsed"
                    )));
                }
                write.as_mut().poll(cx)
            }),
        )
        .await?
    }

    pub async fn finish(mut self) -> Result<(), sqlx::Error> {
        remove(&self.pool, self.id).await?;
        self.id = 0;
        Ok(())
    }
}

async fn remove(pool: &PgPool, id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM deliveries WHERE id=$1 AND instance_id=$2")
        .bind(id)
        .bind(&*INSTANCE)
        .execute(pool)
        .await?;
    Ok(())
}

impl Drop for Delivery {
    fn drop(&mut self) {
        if self.id != 0
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let (pool, id) = (self.pool.clone(), self.id);
            runtime.spawn(async move {
                for delay in [0, 50, 250] {
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                    if remove(&pool, id).await.is_ok() {
                        break;
                    }
                }
            });
        }
    }
}
