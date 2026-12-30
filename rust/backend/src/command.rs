//! Commands: at most once for each operation ID, with their events.
use crate::{
    Caller, Error, Job, Result, SETTLE, State, hub, jobs, limit, module::CommandEntry, new_id,
};
use aulora_api::{Call, Code, EPOCH_MS, Id, MAX_CLIENT_FRAME};
use serde_json::{Value, json};
use sqlx::{PgConnection, Postgres, Transaction};
use std::{collections::BTreeMap, time::Duration};
use tokio::{sync::OwnedSemaphorePermit, time::Instant};

/// How far a client's epoch may lie ahead, for servers with different clocks.
const CLOCK_SKEW_MS: i64 = 60_000;
const TRIES: u32 = 6;

/// The open transaction of a command or a job, and what it will announce.
pub struct Ctx {
    /// Don't call `begin` on it. In sqlx 0.9.1, one that is broken off inside of another
    /// transaction rolls back both, and what follows is in none. Use `SAVEPOINT` as SQL.
    pub tx: Transaction<'static, Postgres>,
    pub state: State,
    /// One clock reading for the whole transaction, in milliseconds.
    pub now: i64,
    caller: Option<Caller>,
    events: BTreeMap<String, Vec<(&'static str, Value)>>,
    wakes: Vec<hub::Wake>,
    /// The account's place at the database. Jobs need none.
    _turn: Option<OwnedSemaphorePermit>,
}

impl Ctx {
    pub(crate) async fn begin(state: &State, caller: Option<Caller>) -> Result<Self> {
        let turn = match &caller {
            Some(caller) => Some(state.usage().turn(&caller.user).await?),
            None => None,
        };
        Ok(Self {
            tx: state.pool().begin().await?,
            state: state.clone(),
            now: state.now(),
            caller,
            events: BTreeMap::new(),
            wakes: Vec::new(),
            _turn: turn,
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

    /// Wakes those who came to this call or this meeting without an account.
    pub(crate) fn guests_look(&mut self, id: &Id) {
        self.wakes.push(hub::Wake::Guests(id.clone()));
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

    /// Lets every feature end what somebody who isn't a member any more could go on using.
    pub(crate) async fn member_left(&mut self, user: &Id) -> Result<()> {
        let state = self.state.clone();
        for entry in &state.registry().cleanups {
            (entry.left)(self, user).await?;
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
            publish(&mut self.tx, &stream, events, self.now).await?;
        }
        for wake in std::mem::take(&mut self.wakes) {
            hub::notify(&mut self.tx, &wake).await?;
        }
        self.tx.commit().await?;
        Ok(())
    }
}

/// Appends events to one stream and wakes its readers on commit. [`Ctx::commit`] does
/// this. It is here for a feature whose changes commit in transactions of their own.
/// Call it last, and for several streams in the order of their names.
pub(crate) async fn publish(
    db: &mut PgConnection,
    stream: &str,
    events: Vec<(&'static str, Value)>,
    now: i64,
) -> Result<()> {
    let count = events.len() as i64;
    let head = sqlx::query_scalar::<_, i64>(
        "INSERT INTO stream_heads AS h (stream, head)
         SELECT $1, $2 + streams_from FROM installation
         ON CONFLICT (stream) DO UPDATE SET head = h.head + $2 RETURNING head",
    )
    .bind(stream)
    .bind(count)
    .fetch_one(&mut *db)
    .await?;
    for (i, (kind, data)) in events.into_iter().enumerate() {
        sqlx::query("INSERT INTO stream_events VALUES ($1, $2, $3, $4, $5)")
            .bind(stream)
            .bind(head - count + 1 + i as i64)
            .bind(kind)
            .bind(data)
            .bind(now)
            .execute(&mut *db)
            .await?;
    }
    hub::notify(db, &hub::Wake::Stream(stream.into())).await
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

/// Everything that makes two copies the same command. Whose it is and its ID are
/// in it so that a receipt doesn't tell that two people wrote the same.
fn canonical_call(user: &Id, call: &Call) -> String {
    let mut text = String::new();
    canonical(&json!([user, call.op, call.name]), &mut text);
    canonical(&call.args, &mut text);
    text
}

/// What a receipt remembers of a command: enough to recognize it, and too little
/// to confirm a guess without the server's key.
struct Content {
    text: String,
    digest: String,
}

impl Content {
    const PURPOSE: &'static str = "receipt";

    fn of(state: &State, user: &Id, call: &Call) -> Result<Self> {
        let text = canonical_call(user, call);
        let digest = state.keys().fingerprint(Self::PURPOSE, text.as_bytes());
        let digest = digest.map_err(anyhow::Error::from)?;
        Ok(Self { text, digest })
    }

    /// Whether a receipt is about the same content. It may have been made under
    /// an older key. Without that key this fails, and the command isn't applied.
    fn check(&self, state: &State, known: &str) -> Result<()> {
        if known == self.digest {
            return Ok(());
        }
        let same = state
            .keys()
            .matches(Self::PURPOSE, self.text.as_bytes(), known)
            .map_err(anyhow::Error::from)?;
        if same { Ok(()) } else { Err(reused()) }
    }
}

fn reused() -> Error {
    Error::conflict("That operation ID was already used for something else.")
}

fn check_epoch(call: &Call, now: i64) -> Result<()> {
    in_epoch(call.epoch, now)
}

/// Whether a client may still start something new under this epoch.
pub(crate) fn in_epoch(epoch: i64, now: i64) -> Result<()> {
    if epoch > now + CLOCK_SKEW_MS {
        return Err(Error::invalid("The epoch is in the future."));
    }
    if epoch <= now - EPOCH_MS {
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

/// A command that is committed, and what its answer has to wait for.
pub(crate) struct Performed {
    pub output: Value,
    /// Nobody may hear of it earlier, see [`not_before`].
    pub not_before: Option<Instant>,
    /// It ended the session that sent it, so nothing else may follow it there.
    pub last: bool,
}

/// When the answer to a command that has just been committed may leave, if it
/// takes access away. A reader that was allowed just before the commit stops
/// writing at its own deadline, so this needs no list of readers.
pub(crate) fn not_before(state: &State, name: &str) -> Option<Instant> {
    let entry = state.registry().commands.get(name)?;
    entry.revokes.then(|| Instant::now() + SETTLE)
}

/// Runs a command once. A repeat with the same content gets the first answer,
/// even under another epoch.
pub async fn execute(state: &State, caller: &Caller, call: &Call) -> Result<Value> {
    let done = perform(state, caller, call).await?;
    if let Some(at) = done.not_before {
        tokio::time::sleep_until(at).await;
    }
    Ok(done.output)
}

/// Like [`execute`], for a caller that has other things to do until the answer
/// may leave. It must not answer before that.
pub(crate) async fn perform(state: &State, caller: &Caller, call: &Call) -> Result<Performed> {
    let entry = *state
        .registry()
        .commands
        .get(call.name.as_str())
        .ok_or_else(|| Error::invalid("This server doesn't know that command."))?;
    state.usage().change(&caller.user)?;
    let content = Content::of(state, &caller.user, call)?;
    limit::guess(state, caller, entry.guesses).await?;
    let mut tries = 1;
    let (output, last) = loop {
        match attempt(state, caller, call, &content, entry).await {
            Err(e) if e.lost_race() && tries < TRIES => {
                let pause = rand::random_range(5..40) * u64::from(tries);
                tokio::time::sleep(Duration::from_millis(pause)).await;
                tries += 1;
            }
            result => break result?,
        }
    };
    Ok(Performed {
        output,
        // A repeat waits too: the first copy may have committed just now.
        not_before: not_before(state, &call.name),
        last,
    })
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

/// The output, and whether the command ended the session that sent it.
async fn attempt(
    state: &State,
    caller: &Caller,
    call: &Call,
    content: &Content,
    entry: CommandEntry,
) -> Result<(Value, bool)> {
    let mut ctx = Ctx::begin(state, Some(caller.clone())).await?;
    let now = ctx.now;
    // First of all, so that a second copy waits here for the first to finish.
    let (known, output, fence) = sqlx::query_as::<_, (String, Option<Value>, i64)>(
        "INSERT INTO receipts (user_id, op, digest, created_at) VALUES ($1, $2, $3, $4)
         ON CONFLICT (user_id, op) DO UPDATE SET op = excluded.op
         RETURNING digest, output, fence",
    )
    .bind(caller.user.as_str())
    .bind(call.op.as_str())
    .bind(&content.digest)
    .bind(now)
    .fetch_one(ctx.db())
    .await?;
    caller.again(ctx.db(), now, true).await?;
    content.check(state, &known)?;
    if let Some(output) = output {
        return Ok((output, false));
    }
    if call.epoch < fence {
        return Err(expired());
    }
    check_epoch(call, now)?;
    let output = (entry.run)(&mut ctx, call.args.clone()).await?;
    sqlx::query("UPDATE receipts SET output = $3, created_at = $4 WHERE user_id = $1 AND op = $2")
        .bind(caller.user.as_str())
        .bind(call.op.as_str())
        .bind(&output)
        .bind(now)
        .execute(ctx.db())
        .await?;
    let last = entry.revokes
        && match caller.again(ctx.db(), now, false).await {
            Ok(()) => false,
            Err(e) if e.code() == Code::SignInRequired => true,
            Err(e) => return Err(e),
        };
    ctx.commit().await?;
    Ok((output, last))
}

/// What became of an operation. `None` means that nothing was committed and
/// that no copy from an epoch before `call.epoch` ever will be. An output may
/// have been committed just now, so it has to wait for [`not_before`] as well.
pub async fn check(state: &State, caller: &Caller, call: &Call) -> Result<Option<Value>> {
    // It leaves a receipt as well, whatever it asks about.
    state.usage().change(&caller.user)?;
    let content = Content::of(state, &caller.user, call)?;
    let mut ctx = Ctx::begin(state, Some(caller.clone())).await?;
    let now = ctx.now;
    check_epoch(call, now)?;
    // Waits for a copy that is still running, then either sees its output or
    // leaves the fence that stops every later copy. The fence has to outlive every
    // epoch that it is for, so a receipt without an output is kept from now on.
    let (known, output) = sqlx::query_as::<_, (String, Option<Value>)>(
        "INSERT INTO receipts AS r (user_id, op, digest, fence, created_at)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (user_id, op) DO UPDATE SET fence = greatest(r.fence, $4),
            created_at = CASE WHEN r.output IS NULL THEN greatest(r.created_at, $5)
                         ELSE r.created_at END
         RETURNING digest, output",
    )
    .bind(caller.user.as_str())
    .bind(call.op.as_str())
    .bind(&content.digest)
    .bind(call.epoch)
    .bind(now)
    .fetch_one(ctx.db())
    .await?;
    caller.again(ctx.db(), now, true).await?;
    content.check(state, &known)?;
    ctx.commit().await?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Env, Handle, Module, Settings, support};
    use aulora_api::Command;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde::{Deserialize, Serialize};

    fn call(args: &str) -> Call {
        Call {
            op: Id::new("a").unwrap(),
            epoch: 1,
            name: "x".into(),
            args: serde_json::from_str(args).unwrap(),
        }
    }

    #[test]
    fn a_command_is_the_same_in_any_key_order_and_nothing_else() {
        let content = |user: &str, call: &Call| canonical_call(&Id::new(user).unwrap(), call);
        let first = call(r#"{"a":1,"b":[{"c":2,"d":3}]}"#);
        let one = content("mira", &first);
        assert_eq!(
            one,
            content("mira", &call(r#"{"b":[{"d":3,"c":2}],"a":1}"#))
        );
        for other in [
            r#"{"a":"1","b":[{"c":2,"d":3}]}"#,
            r#"{"a":1,"b":[{"c":2},{"d":3}]}"#,
            r#"{"a":1,"b":[{"c":2,"d":3}],"e":null}"#,
        ] {
            assert_ne!(one, content("mira", &call(other)), "{other}");
        }
        // Equal texts of two people, or in two messages, look different.
        assert_ne!(one, content("theo", &first));
        let mut again = first.clone();
        again.op = Id::new("b").unwrap();
        assert_ne!(one, content("mira", &again));
        again = first;
        again.name = "y".into();
        assert_ne!(one, content("mira", &again));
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
    #[derive(Serialize, Deserialize)]
    struct Note {
        text: String,
    }
    impl Command for Note {
        const NAME: &'static str = "test.note";
        type Output = Id;
    }
    impl Handle for Note {
        async fn run(self, ctx: &mut Ctx) -> Result<Id> {
            // Another one each time, so a second run would show.
            Ok(ctx.new_id())
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn questions_about_commands_count_as_changes() {
        let feature = vec![Module::new().command::<Note>()];
        let Some(server) = support::server(feature).await else {
            return;
        };
        let (mira, _) = server.sign_in("mira").await;
        let mut refused = None;
        for i in 0..50 {
            while server.state.usage().change(&mira.user).is_ok() {}
            let op = format!("made-up-{i}");
            let text = "never sent".into();
            let asked = support::call(&op, server.now(), &Note { text });
            // On a slow computer there can be room for one more by now.
            if let Err(why) = check(&server.state, &mira, &asked).await {
                refused = Some((op, why.code()));
                break;
            }
        }
        let (op, why) = refused.expect("nothing slows it down");
        assert_eq!(why, Code::RateLimited);
        let left: i64 = sqlx::query_scalar("SELECT count(*) FROM receipts WHERE op = $1")
            .bind(op)
            .fetch_one(server.state.pool())
            .await
            .unwrap();
        assert_eq!(left, 0, "and it left nothing");
        server.close().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_retry_is_recognized_after_a_rotation_a_restart_and_elsewhere() {
        let feature = || vec![Module::new().command::<Note>()];
        let Some(server) = support::server(feature()).await else {
            return;
        };
        let note = |op: &str, text: &str| {
            let text = text.into();
            support::call(op, server.now(), &Note { text })
        };
        let (mira, _) = server.sign_in("mira").await;
        let first = &server.state;
        let output = execute(first, &mira, &note("a", "yes")).await.unwrap();
        execute(first, &mira, &note("b", "yes")).await.unwrap();
        let digests: Vec<String> = sqlx::query_scalar("SELECT digest FROM receipts")
            .fetch_all(first.pool())
            .await
            .unwrap();
        assert!(digests.iter().all(|d| d.starts_with("aulora-mac-v1.1.")));
        assert_ne!(digests[0], digests[1]);

        // The operator moves to another key. This process goes on, and a second
        // one starts with the new settings.
        let key = STANDARD.encode([1; 32]);
        let old = format!(r#"{{"1":{{"AULORA_ENCRYPTION_KEY":"{}"}}}}"#, support::KEY);
        let rotated = first
            .env()
            .with("AULORA_ENCRYPTION_KEY", &key)
            .with("AULORA_ENCRYPTION_KEY_VERSION", "2");
        let both = rotated.with("AULORA_RETIRED_KEYS", &old);
        crate::keys::rotate_to(first, &both).await.unwrap();
        let restart = async |env: Env| {
            let settings = Settings {
                env,
                ..first.settings().clone()
            };
            let started = crate::start(first.pool().clone(), settings, feature()).await;
            started.unwrap().1
        };
        let second = restart(both).await;
        for state in [first, &second] {
            let again = note("a", "yes");
            assert_eq!(execute(state, &mira, &again).await.unwrap(), output);
            let known = check(state, &mira, &again).await.unwrap();
            assert_eq!(known.as_ref(), Some(&output));
            let changed = note("a", "no");
            let refused = execute(state, &mira, &changed).await.unwrap_err();
            assert_eq!(refused.code(), Code::Conflict);
            let refused = check(state, &mira, &changed).await.unwrap_err();
            assert_eq!(refused.code(), Code::Conflict);
        }
        // And from the new key back to the server that was there before.
        let output = execute(&second, &mira, &note("c", "new")).await.unwrap();
        let again = execute(first, &mira, &note("c", "new")).await.unwrap();
        assert_eq!(again, output);

        // Without the old key the server can't tell, so it applies nothing.
        let forgetful = restart(rotated).await;
        for text in ["yes", "no"] {
            let unsure = execute(&forgetful, &mira, &note("a", text)).await;
            assert_eq!(unsure.unwrap_err().code(), Code::Unavailable);
        }
        let receipts: i64 = sqlx::query_scalar("SELECT count(*) FROM receipts")
            .fetch_one(first.pool())
            .await
            .unwrap();
        assert_eq!(receipts, 3);
        server.close().await;
    }
}
