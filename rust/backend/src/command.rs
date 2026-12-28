//! Commands: at most once for each operation ID, with their events.
use crate::{Caller, Error, Job, Result, SETTLE, State, hub, jobs, new_id};
use aulora_api::{Call, Code, EPOCH_MS, Id, MAX_CLIENT_FRAME};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, Postgres, Transaction};
use std::{collections::BTreeMap, time::Duration};

/// How far a client's epoch may lie ahead, for servers with different clocks.
const CLOCK_SKEW_MS: i64 = 60_000;
const TRIES: u32 = 6;

/// The open transaction of a command or a job, and what it will announce.
pub struct Ctx {
    pub tx: Transaction<'static, Postgres>,
    pub state: State,
    /// One clock reading for the whole transaction, in milliseconds.
    pub now: i64,
    caller: Option<Caller>,
    events: BTreeMap<String, Vec<(&'static str, Value)>>,
    wakes: Vec<hub::Wake>,
}

impl Ctx {
    pub(crate) async fn begin(state: &State, caller: Option<Caller>) -> Result<Self> {
        Ok(Self {
            tx: state.pool().begin().await?,
            state: state.clone(),
            now: state.now(),
            caller,
            events: BTreeMap::new(),
            wakes: Vec::new(),
        })
    }

    pub fn db(&mut self) -> &mut PgConnection {
        &mut self.tx
    }

    /// The account that sent the command. Jobs have none.
    pub fn caller(&self) -> Result<&Caller> {
        self.caller.as_ref().ok_or_else(Error::sign_in)
    }

    pub fn user(&self) -> Result<Id> {
        Ok(self.caller()?.user.clone())
    }

    pub fn new_id(&self) -> Id {
        new_id(self.now)
    }

    /// Announces a change on commit. `data` is stored unencrypted, so send IDs
    /// and let the stream's `hydrate` read the content for each reader.
    pub fn emit(&mut self, stream: impl Into<String>, kind: &'static str, data: Value) {
        self.events
            .entry(stream.into())
            .or_default()
            .push((kind, data));
    }

    /// Call after changing what someone may see. Their sockets check every
    /// subscription again, and features end what is no longer allowed, see
    /// [`Cleanup::access`](crate::Cleanup::access). With no user, everyone's do.
    pub fn access_changed(&mut self, user: Option<&Id>) {
        self.wakes.push(hub::Wake::Access(user.cloned()));
    }

    /// Lets every feature clean up after these sessions. Call it in the
    /// transaction that ends them, and with every ID that ends.
    pub async fn sessions_ended(&mut self, user: &Id, sessions: &[Id]) -> Result<()> {
        if sessions.is_empty() {
            return Ok(());
        }
        let state = self.state.clone();
        for entry in &state.registry().cleanups {
            (entry.sessions)(self, user, sessions).await?;
        }
        Ok(())
    }

    /// Lets every feature remove what is personal to a deleted account.
    pub async fn account_ended(&mut self, user: &Id) -> Result<()> {
        let state = self.state.clone();
        for entry in &state.registry().cleanups {
            (entry.account)(self, user).await?;
        }
        Ok(())
    }

    /// Lets every feature end what the changes of access no longer allow.
    async fn access_ended(&mut self) -> Result<()> {
        let mut users: Vec<Option<Id>> = Vec::new();
        for wake in &self.wakes {
            if let hub::Wake::Access(user) = wake
                && !users.contains(user)
            {
                users.push(user.clone());
            }
        }
        if users.contains(&None) {
            users = vec![None];
        }
        let state = self.state.clone();
        for user in &users {
            for entry in &state.registry().cleanups {
                (entry.access)(self, user.as_ref()).await?;
            }
        }
        Ok(())
    }

    /// Queues a job in this transaction. With a key, a second request while
    /// one waits is dropped, and while one runs makes it run once more.
    pub async fn enqueue<J: Job>(&mut self, job: &J, key: Option<&str>, run_at: i64) -> Result<()> {
        let now = self.now;
        jobs::enqueue(&mut self.tx, now, job, key, run_at).await
    }

    /// Writes the events and wakes, then commits. Jobs call this. A command is
    /// committed for you, with its receipt.
    pub async fn commit(mut self) -> Result<()> {
        // Before the streams are locked, because this can lock other rows.
        self.access_ended().await?;
        // A BTreeMap: every transaction locks its streams in the same order.
        for (stream, events) in std::mem::take(&mut self.events) {
            let count = events.len() as i64;
            let head = sqlx::query_scalar::<_, i64>(
                "INSERT INTO stream_heads AS h (stream, head) VALUES ($1, $2)
                 ON CONFLICT (stream) DO UPDATE SET head = h.head + $2 RETURNING head",
            )
            .bind(&stream)
            .bind(count)
            .fetch_one(&mut *self.tx)
            .await?;
            for (i, (kind, data)) in events.into_iter().enumerate() {
                sqlx::query("INSERT INTO stream_events VALUES ($1, $2, $3, $4, $5)")
                    .bind(&stream)
                    .bind(head - count + 1 + i as i64)
                    .bind(kind)
                    .bind(data)
                    .bind(self.now)
                    .execute(&mut *self.tx)
                    .await?;
            }
            hub::notify(&mut self.tx, &hub::Wake::Stream(stream)).await?;
        }
        for wake in std::mem::take(&mut self.wakes) {
            hub::notify(&mut self.tx, &wake).await?;
        }
        self.tx.commit().await?;
        Ok(())
    }
}

/// Object keys in a fixed order, whatever order the client or a library used.
fn canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<_> = map.iter().collect();
            keys.sort_by_key(|(key, _)| *key);
            out.push('{');
            for (key, value) in keys {
                out.push_str(&Value::from(key.as_str()).to_string());
                out.push(':');
                canonical(value, out);
                out.push(',');
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for item in items {
                canonical(item, out);
                out.push(',');
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

fn digest(call: &Call) -> Vec<u8> {
    let mut text = Value::from(call.name.as_str()).to_string();
    canonical(&call.args, &mut text);
    Sha256::digest(text.as_bytes()).to_vec()
}

fn reused() -> Error {
    Error::conflict("That operation ID was already used for something else.")
}

fn check_epoch(call: &Call, now: i64) -> Result<()> {
    if call.epoch > now + CLOCK_SKEW_MS {
        return Err(Error::invalid("The epoch is in the future."));
    }
    if call.epoch <= now - EPOCH_MS {
        return Err(expired());
    }
    Ok(())
}

fn expired() -> Error {
    Error::new(
        Code::Expired,
        "This was never sent, and it's too old to send now.",
    )
}

/// Runs a command once. A repeat with the same content gets the first answer,
/// even under another epoch.
pub async fn execute(state: &State, caller: &Caller, call: &Call) -> Result<Value> {
    let entry = *state
        .registry()
        .commands
        .get(call.name.as_str())
        .ok_or_else(|| Error::invalid("This server doesn't know that command."))?;
    let digest = digest(call);
    let mut tries = 1;
    let output = loop {
        match attempt(state, caller, call, &digest, entry.run).await {
            Err(e) if e.lost_race() && tries < TRIES => {
                let pause = rand::random_range(5..40) * u64::from(tries);
                tokio::time::sleep(Duration::from_millis(pause)).await;
                tries += 1;
            }
            result => break result?,
        }
    };
    if entry.revokes {
        // A reader that was allowed just before the commit stops writing at its
        // own deadline, so this needs no list of readers. A repeat waits too.
        tokio::time::sleep(SETTLE).await;
    }
    Ok(output)
}

/// What a frame says before its arguments. Only its start is looked at, so a
/// large frame that nobody asked for is never parsed.
pub(crate) fn head(frame: &[u8]) -> Option<Value> {
    const ARGS: &[u8] = b"\"args\"";
    let start = &frame[..frame.len().min(512)];
    let at = start.windows(ARGS.len()).position(|part| part == ARGS)?;
    let mut text = start[..at].to_vec();
    text.extend_from_slice(b"\"args\":null}");
    serde_json::from_slice(&text).ok()
}

/// Whether a frame is small enough for the command that it names. Ask before
/// parsing it.
pub(crate) fn fits(state: &State, frame: &[u8]) -> bool {
    frame.len() <= MAX_CLIENT_FRAME
        || head(frame).is_some_and(|head| {
            let name = head["name"].as_str().unwrap_or_default();
            let entry = state.registry().commands.get(name);
            entry.is_some_and(|entry| entry.large)
        })
}

type Run = for<'a> fn(
    &'a mut Ctx,
    Value,
) -> std::pin::Pin<Box<dyn Future<Output = Result<Value>> + Send + 'a>>;

async fn attempt(
    state: &State,
    caller: &Caller,
    call: &Call,
    digest: &[u8],
    run: Run,
) -> Result<Value> {
    let mut ctx = Ctx::begin(state, Some(caller.clone())).await?;
    let now = ctx.now;
    // First of all, so that a second copy waits here for the first to finish.
    let (known, output, fence) = sqlx::query_as::<_, (Vec<u8>, Option<Value>, i64)>(
        "INSERT INTO receipts (user_id, op, digest, created_at) VALUES ($1, $2, $3, $4)
         ON CONFLICT (user_id, op) DO UPDATE SET op = excluded.op
         RETURNING digest, output, fence",
    )
    .bind(caller.user.as_str())
    .bind(call.op.as_str())
    .bind(digest)
    .bind(now)
    .fetch_one(ctx.db())
    .await?;
    caller.again(ctx.db(), now, true).await?;
    if known != digest {
        return Err(reused());
    }
    if let Some(output) = output {
        return Ok(output);
    }
    if call.epoch < fence {
        return Err(expired());
    }
    check_epoch(call, now)?;
    let output = run(&mut ctx, call.args.clone()).await?;
    sqlx::query("UPDATE receipts SET output = $3, created_at = $4 WHERE user_id = $1 AND op = $2")
        .bind(caller.user.as_str())
        .bind(call.op.as_str())
        .bind(&output)
        .bind(now)
        .execute(ctx.db())
        .await?;
    ctx.commit().await?;
    Ok(output)
}

/// What became of an operation. `None` means that nothing was committed and
/// that no copy from an epoch before `call.epoch` ever will be.
pub async fn check(state: &State, caller: &Caller, call: &Call) -> Result<Option<Value>> {
    let digest = digest(call);
    let mut ctx = Ctx::begin(state, Some(caller.clone())).await?;
    let now = ctx.now;
    check_epoch(call, now)?;
    // Waits for a copy that is still running, then either sees its output or
    // leaves the fence that stops every later copy.
    let (known, output) = sqlx::query_as::<_, (Vec<u8>, Option<Value>)>(
        "INSERT INTO receipts AS r (user_id, op, digest, fence, created_at)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (user_id, op) DO UPDATE SET fence = greatest(r.fence, $4)
         RETURNING digest, output",
    )
    .bind(caller.user.as_str())
    .bind(call.op.as_str())
    .bind(&digest)
    .bind(call.epoch)
    .bind(now)
    .fetch_one(ctx.db())
    .await?;
    caller.again(ctx.db(), now, true).await?;
    if known != digest {
        return Err(reused());
    }
    ctx.commit().await?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(args: &str) -> Call {
        Call {
            op: Id::new("a").unwrap(),
            epoch: 1,
            name: "x".into(),
            args: serde_json::from_str(args).unwrap(),
        }
    }

    #[test]
    fn a_digest_ignores_key_order_and_nothing_else() {
        let one = digest(&call(r#"{"a":1,"b":[{"c":2,"d":3}]}"#));
        assert_eq!(one, digest(&call(r#"{"b":[{"d":3,"c":2}],"a":1}"#)));
        for other in [
            r#"{"a":"1","b":[{"c":2,"d":3}]}"#,
            r#"{"a":1,"b":[{"c":2},{"d":3}]}"#,
            r#"{"a":1,"b":[{"c":2,"d":3}],"e":null}"#,
        ] {
            assert_ne!(one, digest(&call(other)), "{other}");
        }
    }

    #[test]
    fn a_head_is_read_without_the_arguments() {
        let name = |text: &str| Some(head(text.as_bytes())?["name"].as_str()?.to_owned());
        let sent = serde_json::to_string(&aulora_api::Client::Command(call(r#"{"b":1}"#)));
        assert_eq!(name(&sent.unwrap()).as_deref(), Some("x"));
        // The arguments may be anything, even broken.
        assert_eq!(name(r#"{ "name" : "x", "args": [[["#).as_deref(), Some("x"));
        let late = format!(r#"{{"op":"{}","name":"x","args":1}}"#, "a".repeat(600));
        for bad in [
            r#"{"args":{"name":"x"}}"#,
            r#"{"kind":"x","args":{}}"#,
            r#"{"name":"x","data":{"args":1}}"#,
            r#"{"name":"x"}"#,
            &late,
            "",
        ] {
            assert_eq!(name(bad), None, "{bad}");
        }
    }

    #[test]
    fn epochs_end_after_two_weeks_and_never_start_early() {
        let mut call = call("null");
        call.epoch = 10 * EPOCH_MS;
        assert!(check_epoch(&call, call.epoch).is_ok());
        assert!(check_epoch(&call, call.epoch + EPOCH_MS - 1).is_ok());
        let late = check_epoch(&call, call.epoch + EPOCH_MS).unwrap_err();
        assert_eq!(late.code(), Code::Expired);
        let early = check_epoch(&call, call.epoch - CLOCK_SKEW_MS - 1).unwrap_err();
        assert_eq!(early.code(), Code::Invalid);
    }
}
