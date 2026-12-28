use crate::{Caller, Error, Result, State, limit, socket::WRITE};
use serde_json::Value;
use sqlx::{PgConnection, Postgres, Transaction};
use tokio::{sync::OwnedSemaphorePermit, time::Instant};

/// A read-only transaction that sees one moment, for one account.
pub struct View {
    pub tx: Transaction<'static, Postgres>,
    pub state: State,
    pub caller: Caller,
    pub now: i64,
    /// Just before the snapshot, and after waiting for a connection.
    pub(crate) began: Instant,
    /// The account's place at the database.
    _turn: OwnedSemaphorePermit,
}

impl View {
    /// Opens the snapshot and proves in it that the session is still good.
    pub(crate) async fn open(state: &State, caller: &Caller) -> Result<Self> {
        let turn = state.usage().turn(&caller.user).await?;
        let now = state.now();
        let mut tx = state.pool().begin().await?;
        // Postgres takes the snapshot with the first statement that reads.
        let began = Instant::now();
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await?;
        caller.again(&mut tx, now, false).await?;
        Ok(Self {
            tx,
            state: state.clone(),
            caller: caller.clone(),
            now,
            began,
            _turn: turn,
        })
    }

    pub fn db(&mut self) -> &mut PgConnection {
        &mut self.tx
    }
}

pub async fn query(state: &State, caller: &Caller, name: &str, args: Value) -> Result<Value> {
    let entry = *state
        .registry()
        .queries
        .get(name)
        .ok_or_else(|| Error::invalid("This server doesn't know that query."))?;
    limit::guess(state, caller, entry.guesses).await?;
    // An answer says what its reader might see when it began. A revoking command answers
    // after [`SETTLE`](crate::SETTLE), and nothing from before may arrive later than that.
    // Few answers take so long. One that does counts only if nobody's access has changed
    // meanwhile, and otherwise the client asks again.
    let began = Instant::now();
    let mut view = View::open(state, caller).await?;
    let answer = (entry.run)(&mut view, args).await?;
    if began.elapsed() > WRITE && state.hub().access_changed(&caller.user, began) {
        return Err(Error::busy());
    }
    Ok(answer)
}
