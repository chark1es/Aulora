//! How many there are of what an owner sees counted. A table with many rows is
//! counted by the checkup and not whenever someone looks.
use crate::Result;
use aulora_api::administration::Count;
use sqlx::{AssertSqlSafe, PgConnection};

/// Up to this many rows are counted at once.
const FEW: i64 = 5_000;

pub(super) struct Counted {
    pub name: &'static str,
    /// What follows `FROM`. An index must serve its condition, if it has one.
    rows: &'static str,
    /// The column with a row's size.
    bytes: Option<&'static str>,
}

/// A feature with a table that belongs here adds a line.
static COUNTED: &[Counted] = &[
    // Uploads that are complete, and every version of a file that is kept.
    Counted {
        name: "files",
        rows: "(SELECT 1 FROM attachments WHERE state = 'ready'
             UNION ALL SELECT 1 FROM file_objects WHERE state = 'live') kept",
        bytes: None,
    },
    // What the quota is about.
    Counted {
        name: "used",
        rows: "storage_used",
        bytes: Some("bytes"),
    },
    Counted {
        name: "deleted",
        rows: "storage_deleted",
        bytes: Some("bytes"),
    },
    Counted {
        name: "members",
        rows: "members",
        bytes: None,
    },
    // Conversations have a key, and the index on it finds the rows without one.
    Counted {
        name: "channels",
        rows: "channels WHERE dm_key IS NULL",
        bytes: None,
    },
    Counted {
        name: "devices",
        rows: "devices",
        bytes: None,
    },
    Counted {
        name: "devices",
        rows: "devices",
        bytes: None,
    },
];

impl Counted {
    /// The number of rows and their size together, for at most `limit` rows.
    async fn count(&self, db: &mut PgConnection, limit: Option<i64>) -> Result<(i64, i64)> {
        // Every part of the statement is a constant above.
        let sql = format!(
            "SELECT count(*), coalesce(sum(bytes), 0)::bigint
             FROM (SELECT {}::bigint AS bytes FROM {} LIMIT $1) part",
            self.bytes.unwrap_or("0"),
            self.rows
        );
        Ok(sqlx::query_as(AssertSqlSafe(sql))
            .bind(limit)
            .fetch_one(db)
            .await?)
    }
}

/// The number and the size, or `None` if no feature has such a table.
pub(super) async fn read(db: &mut PgConnection, name: &str) -> Result<Option<(Count, Count)>> {
    let Some(counted) = COUNTED.iter().find(|counted| counted.name == name) else {
        return Ok(None);
    };
    let (value, bytes) = counted.count(&mut *db, Some(FEW + 1)).await?;
    let pair = |value, bytes, exact| {
        Some((
            Count { value, exact },
            Count {
                value: bytes,
                exact,
            },
        ))
    };
    if value <= FEW {
        return Ok(pair(value, bytes, true));
    }
    let stored: Option<(i64, i64)> =
        sqlx::query_as("SELECT value, bytes FROM instance_counts WHERE name = $1")
            .bind(name)
            .fetch_optional(db)
            .await?;
    // Before the first checkup there are at least as many as were just seen.
    let (value, bytes) = stored.unwrap_or((value, bytes));
    Ok(pair(value, bytes, false))
}

/// Counts everything, for the checkup.
pub(super) async fn measure(db: &mut PgConnection, now: i64) -> Result<()> {
    for counted in COUNTED {
        let (value, bytes) = counted.count(&mut *db, None).await?;
        sqlx::query(
            "INSERT INTO instance_counts VALUES ($1, $2, $3, $4) ON CONFLICT (name)
             DO UPDATE SET value = excluded.value, bytes = excluded.bytes, at = excluded.at",
        )
        .bind(counted.name)
        .bind(value)
        .bind(bytes)
        .bind(now)
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}
