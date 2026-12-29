//! How a feature plugs in. Each feature exports one [`Module`] and lists it in
//! [`crate::modules`]. Two features never share a file.
use crate::{
    CallWatch, Ctx, Env, Error, MeetingWatch, MessageHook, Result, Run, State, View,
    calls::WatchEntry,
    chat::HookEntry,
    import::{self, Check, Import},
    meetings,
};
use aulora_api::Id;
use axum::Router;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{collections::HashMap, pin::Pin, time::Duration};

type Boxed<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;

/// Runs a command inside its transaction. Return an error to undo everything.
///
/// Lock in this order, so that commands can't deadlock: the policy rows, then
/// the feature's rows by table and key. Streams are locked last, on commit.
pub trait Handle: aulora_api::Command {
    /// For a command that takes access away. Its answer waits until nothing
    /// that was allowed before the change can still be written to a socket.
    const REVOKES: bool = false;
    /// For a command with which someone could try out a secret. See [`Guesses`].
    const GUESSES: Guesses = None;

    fn run(self, ctx: &mut Ctx) -> impl Future<Output = Result<Self::Output>> + Send;
}

/// Answers a query from one consistent, read-only snapshot.
///
/// It holds one of the server's few connections until it is done. So don't take a second
/// one from the pool here, nor in a command or in a stream: enough requests at once would
/// all wait for each other. What has to survive a refusal is written before it begins.
pub trait Answer: aulora_api::Query {
    /// For a query with which someone could try out a secret. See [`Guesses`].
    const GUESSES: Guesses = None;

    fn run(self, view: &mut View) -> impl Future<Output = Result<Self::Output>> + Send;
}

/// The name under which each account's tries are counted: ten at once, and one more each
/// minute. They are counted before the transaction begins, so a refusal counts too.
pub type Guesses = Option<&'static str>;

pub struct Event {
    pub seq: i64,
    pub kind: String,
    pub data: Value,
}

/// A live feed, named `prefix` or `prefix:key`.
pub trait Stream: Send + Sync + 'static {
    const PREFIX: &'static str;
    /// For a stream that a device follows for many keys and that nobody looks at by itself,
    /// such as the counts in a list of channels. They are opened after everything else, and
    /// many of them are read together: with `allowed` and `snapshots`.
    const BESIDE: bool = false;

    /// Asked again before every batch. Refuse with `not_found` if this account
    /// shouldn't learn that the stream exists.
    fn authorize(view: &mut View, key: &str) -> impl Future<Output = Result<()>> + Send;

    /// Which of these keys this account may still follow, in their order. A socket asks for
    /// all its streams at once when access has changed, and every 30 seconds. A stream that a
    /// device follows for many keys should answer without asking for each. It must agree with
    /// `authorize`, which has the last word before anything is sent. Only for a stream that is
    /// [`BESIDE`](Self::BESIDE) the others this is the last word.
    fn allowed(view: &mut View, keys: &[String]) -> impl Future<Output = Result<Vec<bool>>> + Send {
        async move {
            let mut allowed = Vec::with_capacity(keys.len());
            for key in keys {
                allowed.push(match Self::authorize(view, key).await {
                    Ok(()) => true,
                    Err(Error::Failure(_)) => false,
                    Err(e) => return Err(e),
                });
            }
            Ok(allowed)
        }
    }

    /// Everything a client needs before it follows events. Keep it bounded.
    fn snapshot(view: &mut View, key: &str) -> impl Future<Output = Result<Value>> + Send;

    /// The same for many keys, in their order. All of them are allowed.
    fn snapshots(
        view: &mut View,
        keys: &[String],
    ) -> impl Future<Output = Result<Vec<Value>>> + Send {
        async move {
            let mut all = Vec::with_capacity(keys.len());
            for key in keys {
                all.push(Self::snapshot(view, key).await?);
            }
            Ok(all)
        }
    }

    /// Fills in the events for this account, in order, one answer for each.
    /// `None` hides an event. By default they go out as stored.
    fn hydrate(
        view: &mut View,
        key: &str,
        events: &[Event],
    ) -> impl Future<Output = Result<Vec<Option<Value>>>> + Send {
        let _ = (view, key);
        let data = events.iter().map(|e| Some(e.data.clone())).collect();
        async move { Ok(data) }
    }

    /// Checks a signal from a client, such as typing, and returns what the
    /// others receive. The caller is already authorized for the stream.
    fn signal(
        view: &mut View,
        key: &str,
        kind: &str,
        data: Value,
    ) -> impl Future<Output = Result<Value>> + Send {
        let _ = (view, key, kind, data);
        async { Err(Error::invalid("This stream takes no signals.")) }
    }
}

/// Jobs of one lane share workers of their own. So a server that answers slowly, or a long
/// piece of work, holds up only jobs of its own kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    /// Work in our own database.
    Usual,
    /// What ends a call or somebody's part in it. Nobody may go on hearing others because
    /// something else takes its time.
    Calls,
    /// Mail. People wait for their codes.
    Letters,
    /// Making devices ring. A call waits for nobody, so nothing else goes before it.
    Rings,
    /// Waking devices, at addresses that members have named.
    Push,
    /// Other services and the storage.
    Outside,
    /// Language and speech models, which take minutes.
    Models,
}

impl Lane {
    pub const ALL: [Self; 7] = [
        Self::Usual,
        Self::Calls,
        Self::Letters,
        Self::Rings,
        Self::Push,
        Self::Outside,
        Self::Models,
    ];

    /// For owners, as the beginning of a sentence.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Usual => "Background work",
            Self::Calls => "Ending calls and putting people out of them",
            Self::Letters => "Mail",
            Self::Rings => "Making devices ring",
            Self::Push => "Waking phones and browsers",
            Self::Outside => "Work with other services and the storage",
            Self::Models => "Work with the language and speech models",
        }
    }

    /// What to look at if its jobs are late.
    pub(crate) fn advice(self) -> &'static str {
        match self {
            Self::Usual => "Restart the server if this doesn't pass.",
            Self::Calls => "See whether LiveKit answers.",
            Self::Letters => "See whether the mail relay answers.",
            Self::Rings | Self::Push => "The push relay or a push service may answer slowly.",
            Self::Outside => "One of them may answer slowly.",
            Self::Models => "The model may be slow, or there is a lot to do.",
        }
    }

    /// Whether people suffer at once if its jobs are late.
    pub(crate) fn is_urgent(self) -> bool {
        matches!(
            self,
            Self::Usual | Self::Calls | Self::Letters | Self::Rings
        )
    }

    /// How many of its jobs run at once in each server.
    pub(crate) fn workers(self) -> usize {
        match self {
            Self::Usual | Self::Push | Self::Outside => 4,
            Self::Calls | Self::Rings => 3,
            Self::Letters | Self::Models => 2,
        }
    }
}

/// Work outside a request. It can run more than once, so make its effects
/// safe to repeat, or write them in [`Run::begin`].
pub trait Job: Serialize + DeserializeOwned + Send + 'static {
    const KIND: &'static str;
    /// After this many tries the job is kept as `dead` for an operator.
    const ATTEMPTS: i32 = 8;
    /// Runs this often, forever, with [`Job::periodic`] as its payload.
    const EVERY: Option<Duration> = None;
    /// Who runs it. A job that waits for another server never belongs to [`Lane::Usual`].
    const LANE: Lane = Lane::Usual;

    fn periodic() -> Option<Self> {
        None
    }
    fn run(self, run: &Run) -> impl Future<Output = Result<()>> + Send;
}

/// Removes what a feature keeps for a session or an account that is ending.
/// It runs in the transaction that ends it, so an error keeps both.
pub trait Cleanup: Send + Sync + 'static {
    /// These sessions of one user end now: signed out, revoked or deleted.
    fn sessions(
        ctx: &mut Ctx,
        user: &Id,
        sessions: &[Id],
    ) -> impl Future<Output = Result<()>> + Send {
        let _ = (ctx, user, sessions);
        async { Ok(()) }
    }

    /// The account is being deleted. Remove what is personal and keep what is
    /// shared history. Its sessions have already ended.
    fn account(ctx: &mut Ctx, user: &Id) -> impl Future<Output = Result<()>> + Send {
        let _ = (ctx, user);
        async { Ok(()) }
    }

    /// This person isn't a member any more: they were removed or banned, or are deleting their
    /// account. End what they could go on using from outside, such as a token that they made.
    fn left(ctx: &mut Ctx, user: &Id) -> impl Future<Output = Result<()>> + Send {
        let _ = (ctx, user);
        async { Ok(()) }
    }

    /// What this account may see or do has changed, or with no user anyone's
    /// may have. End what it no longer allows, such as a seat in a call. It
    /// runs just before the change commits, so an error undoes the change.
    fn access(ctx: &mut Ctx, user: Option<&Id>) -> impl Future<Output = Result<()>> + Send {
        let _ = (ctx, user);
        async { Ok(()) }
    }
}

type CommandFn = for<'a> fn(&'a mut Ctx, Value) -> Boxed<'a, Value>;
type QueryFn = for<'a> fn(&'a mut View, Value) -> Boxed<'a, Value>;
type OnStream<T> = for<'a> fn(&'a mut View, &'a str) -> Boxed<'a, T>;
type AllowedFn = for<'a> fn(&'a mut View, &'a [String]) -> Boxed<'a, Vec<bool>>;
type SnapshotsFn = for<'a> fn(&'a mut View, &'a [String]) -> Boxed<'a, Vec<Value>>;
type HydrateFn = for<'a> fn(&'a mut View, &'a str, &'a [Event]) -> Boxed<'a, Vec<Option<Value>>>;
type SignalFn = for<'a> fn(&'a mut View, &'a str, &'a str, Value) -> Boxed<'a, Value>;
type JobFn = for<'a> fn(&'a Run, Value) -> Boxed<'a, ()>;
type EndSessions = for<'a> fn(&'a mut Ctx, &'a Id, &'a [Id]) -> Boxed<'a, ()>;
type EndAccount = for<'a> fn(&'a mut Ctx, &'a Id) -> Boxed<'a, ()>;
type EndAccess = for<'a> fn(&'a mut Ctx, Option<&'a Id>) -> Boxed<'a, ()>;

fn args<T: DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value).map_err(|_| Error::malformed())
}

fn command<C: Handle>(ctx: &mut Ctx, value: Value) -> Boxed<'_, Value> {
    Box::pin(async move { Ok(serde_json::to_value(args::<C>(value)?.run(ctx).await?)?) })
}
fn query<Q: Answer>(view: &mut View, value: Value) -> Boxed<'_, Value> {
    Box::pin(async move { Ok(serde_json::to_value(args::<Q>(value)?.run(view).await?)?) })
}
fn authorize<'a, S: Stream>(view: &'a mut View, key: &'a str) -> Boxed<'a, ()> {
    Box::pin(S::authorize(view, key))
}
fn allowed<'a, S: Stream>(view: &'a mut View, keys: &'a [String]) -> Boxed<'a, Vec<bool>> {
    Box::pin(async move {
        let allowed = S::allowed(view, keys).await?;
        if allowed.len() != keys.len() {
            return Err(anyhow::anyhow!("{} answered for the wrong keys", S::PREFIX).into());
        }
        Ok(allowed)
    })
}
fn snapshot<'a, S: Stream>(view: &'a mut View, key: &'a str) -> Boxed<'a, Value> {
    Box::pin(S::snapshot(view, key))
}
fn snapshots<'a, S: Stream>(view: &'a mut View, keys: &'a [String]) -> Boxed<'a, Vec<Value>> {
    Box::pin(async move {
        let all = S::snapshots(view, keys).await?;
        if all.len() != keys.len() {
            return Err(anyhow::anyhow!("{} answered for the wrong keys", S::PREFIX).into());
        }
        Ok(all)
    })
}
fn hydrate<'a, S: Stream>(
    view: &'a mut View,
    key: &'a str,
    events: &'a [Event],
) -> Boxed<'a, Vec<Option<Value>>> {
    Box::pin(async move {
        let data = S::hydrate(view, key, events).await?;
        if data.len() != events.len() {
            return Err(anyhow::anyhow!("{} answered for the wrong events", S::PREFIX).into());
        }
        Ok(data)
    })
}
fn signal<'a, S: Stream>(
    view: &'a mut View,
    key: &'a str,
    kind: &'a str,
    data: Value,
) -> Boxed<'a, Value> {
    Box::pin(S::signal(view, key, kind, data))
}
fn job<J: Job>(run: &Run, payload: Value) -> Boxed<'_, ()> {
    Box::pin(async move { serde_json::from_value::<J>(payload)?.run(run).await })
}

fn end_sessions<'a, C: Cleanup>(
    ctx: &'a mut Ctx,
    user: &'a Id,
    sessions: &'a [Id],
) -> Boxed<'a, ()> {
    Box::pin(C::sessions(ctx, user, sessions))
}
fn end_account<'a, C: Cleanup>(ctx: &'a mut Ctx, user: &'a Id) -> Boxed<'a, ()> {
    Box::pin(C::account(ctx, user))
}
fn end_member<'a, C: Cleanup>(ctx: &'a mut Ctx, user: &'a Id) -> Boxed<'a, ()> {
    Box::pin(C::left(ctx, user))
}
fn end_access<'a, C: Cleanup>(ctx: &'a mut Ctx, user: Option<&'a Id>) -> Boxed<'a, ()> {
    Box::pin(C::access(ctx, user))
}

#[derive(Clone, Copy)]
pub(crate) struct CommandEntry {
    pub run: CommandFn,
    pub revokes: bool,
    pub large: bool,
    pub guesses: Guesses,
}
#[derive(Clone, Copy)]
pub(crate) struct QueryEntry {
    pub run: QueryFn,
    pub guesses: Guesses,
}
#[derive(Clone, Copy)]
pub(crate) struct StreamEntry {
    pub authorize: OnStream<()>,
    pub allowed: AllowedFn,
    pub snapshot: OnStream<Value>,
    pub snapshots: SnapshotsFn,
    pub beside: bool,
    pub hydrate: HydrateFn,
    pub signal: SignalFn,
}
#[derive(Clone)]
pub(crate) struct JobEntry {
    pub run: JobFn,
    pub attempts: i32,
    pub lane: Lane,
    pub every: Option<(Duration, Value)>,
}

#[derive(Clone, Copy)]
pub(crate) struct CleanupEntry {
    pub sessions: EndSessions,
    pub account: EndAccount,
    pub left: EndAccount,
    pub access: EndAccess,
}

/// A feature that clients can ask for by name.
#[derive(Clone, Copy)]
pub(crate) struct Capability {
    name: &'static str,
    /// Whether this server has the settings that it needs.
    ready: fn(&Env) -> bool,
}

/// Where a feature keeps what the server's key has sealed or marked.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sealed {
    pub table: &'static str,
    pub column: &'static str,
    pub holds: Holds,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Holds {
    /// One sealed text, or one in this field of a JSON object.
    Text {
        field: Option<&'static str>,
        scope: &'static str,
        /// SQL for the ID that the seal is bound to.
        record: &'static str,
    },
    /// A keyed digest that is compared under the key that made it. The rows end by
    /// themselves, and until then they need that key.
    Mark,
    /// A keyed digest that nobody compares under an older key. A new one is made.
    Passing,
}

/// One feature: its tables, commands, queries, streams, jobs and extra routes.
#[derive(Default)]
pub struct Module {
    pub(crate) migrations: Vec<(i64, &'static str, &'static str)>,
    pub(crate) commands: Vec<(&'static str, CommandEntry)>,
    pub(crate) queries: Vec<(&'static str, QueryEntry)>,
    pub(crate) streams: Vec<(&'static str, StreamEntry)>,
    pub(crate) jobs: Vec<(&'static str, JobEntry)>,
    pub(crate) cleanups: Vec<CleanupEntry>,
    pub(crate) message_hooks: Vec<HookEntry>,
    pub(crate) append_only: Vec<&'static str>,
    pub(crate) kept: Vec<&'static str>,
    pub(crate) sealed: Vec<Sealed>,
    pub(crate) capabilities: Vec<Capability>,
    pub(crate) call_watches: Vec<WatchEntry>,
    pub(crate) meeting_watches: Vec<meetings::WatchEntry>,
    pub(crate) routes: Option<Router<State>>,
    pub(crate) imports: Vec<import::Entry>,
    pub(crate) import_checks: Vec<import::CheckEntry>,
}

impl Module {
    pub fn new() -> Self {
        Self::default()
    }
    /// Use a version from the feature's range in the execution plan. Never
    /// change a migration that has been merged.
    pub fn migration(mut self, version: i64, name: &'static str, sql: &'static str) -> Self {
        self.migrations.push((version, name, sql));
        self
    }
    /// The server may read this table and add to it, but never change a row.
    /// It holds only where the server has a database role of its own.
    pub fn append_only(mut self, table: &'static str) -> Self {
        self.append_only.push(table);
        self
    }
    /// The server may change rows of this table, and never delete one.
    pub fn kept(mut self, table: &'static str) -> Self {
        self.kept.push(table);
        self
    }
    /// This column holds texts that are sealed under `scope` for the record that the
    /// SQL gives, `''` for none. Every sealed column has to be named, so that a new key
    /// reaches it. A test that leaves something sealed elsewhere fails when it closes
    /// its server.
    pub fn sealed(
        mut self,
        table: &'static str,
        column: &'static str,
        scope: &'static str,
        record: &'static str,
    ) -> Self {
        let field = None;
        let holds = Holds::Text {
            field,
            scope,
            record,
        };
        self.sealed.push(Sealed {
            table,
            column,
            holds,
        });
        self
    }
    /// The same for one field of a JSON column. Rows without the field are fine.
    pub fn sealed_field(
        mut self,
        (table, column, field): (&'static str, &'static str, &'static str),
        scope: &'static str,
        record: &'static str,
    ) -> Self {
        let field = Some(field);
        let holds = Holds::Text {
            field,
            scope,
            record,
        };
        self.sealed.push(Sealed {
            table,
            column,
            holds,
        });
        self
    }
    /// This column holds fingerprints that are compared later. Rows must end by
    /// themselves, because they keep an older key in use for as long.
    pub fn marked(mut self, table: &'static str, column: &'static str) -> Self {
        let holds = Holds::Mark;
        self.sealed.push(Sealed {
            table,
            column,
            holds,
        });
        self
    }
    /// This column holds fingerprints that nothing depends on once the key is another.
    pub fn marked_for_now(mut self, table: &'static str, column: &'static str) -> Self {
        let holds = Holds::Passing;
        self.sealed.push(Sealed {
            table,
            column,
            holds,
        });
        self
    }
    pub fn command<C: Handle>(mut self) -> Self {
        let entry = CommandEntry {
            run: command::<C>,
            revokes: C::REVOKES,
            large: C::LARGE,
            guesses: C::GUESSES,
        };
        self.commands.push((C::NAME, entry));
        self
    }
    pub fn query<Q: Answer>(mut self) -> Self {
        let entry = QueryEntry {
            run: query::<Q>,
            guesses: Q::GUESSES,
        };
        self.queries.push((Q::NAME, entry));
        self
    }
    pub fn stream<S: Stream>(mut self) -> Self {
        let entry = StreamEntry {
            authorize: authorize::<S>,
            allowed: allowed::<S>,
            snapshot: snapshot::<S>,
            snapshots: snapshots::<S>,
            beside: S::BESIDE,
            hydrate: hydrate::<S>,
            signal: signal::<S>,
        };
        self.streams.push((S::PREFIX, entry));
        self
    }
    pub fn job<J: Job>(mut self) -> Self {
        let every = J::EVERY.map(|every| {
            let payload = J::periodic().expect("a periodic job needs a payload");
            (
                every,
                serde_json::to_value(payload).expect("a payload is JSON"),
            )
        });
        let entry = JobEntry {
            run: job::<J>,
            attempts: J::ATTEMPTS,
            lane: J::LANE,
            every,
        };
        self.jobs.push((J::KIND, entry));
        self
    }
    pub fn cleanup<C: Cleanup>(mut self) -> Self {
        self.cleanups.push(CleanupEntry {
            sessions: end_sessions::<C>,
            account: end_account::<C>,
            left: end_member::<C>,
            access: end_access::<C>,
        });
        self
    }
    /// Moves this feature's part of one 1.x table. See [`crate::import`].
    pub fn import<I: Import>(mut self) -> Self {
        self.imports.push(import::Entry::new::<I>());
        self
    }
    /// Compares what the whole feature does after an import with 1.x.
    pub fn import_check<C: Check>(mut self) -> Self {
        self.import_checks.push(import::CheckEntry::new::<C>());
        self
    }
    /// Takes part in the transaction of every message, see the chat README.
    pub fn message_hook<H: MessageHook>(mut self) -> Self {
        self.message_hooks.push(HookEntry::of::<H>());
        self
    }
    /// Announced in the public configuration, so that clients can show the feature.
    pub fn capability(self, name: &'static str) -> Self {
        self.capability_if(name, |_| true)
    }
    /// The same for a feature that needs settings. It is announced only on a
    /// server that has them.
    pub fn capability_if(mut self, name: &'static str, ready: fn(&Env) -> bool) -> Self {
        self.capabilities.push(Capability { name, ready });
        self
    }
    /// Follows calls, and may have a say in them.
    pub fn watch_calls<W: CallWatch>(mut self) -> Self {
        self.call_watches.push(WatchEntry::new::<W>());
        self
    }
    /// Follows meetings, and keeps their copies in people's calendars.
    pub fn watch_meetings<W: MeetingWatch>(mut self) -> Self {
        self.meeting_watches.push(meetings::WatchEntry::new::<W>());
        self
    }
    /// Plain HTTP, for what can't be a command: sign-in, uploads, callbacks.
    /// Each route checks access itself.
    pub fn routes(mut self, routes: Router<State>) -> Self {
        self.routes = Some(match self.routes.take() {
            Some(old) => old.merge(routes),
            None => routes,
        });
        self
    }
}

pub(crate) struct Registry {
    pub commands: HashMap<&'static str, CommandEntry>,
    pub queries: HashMap<&'static str, QueryEntry>,
    pub streams: HashMap<&'static str, StreamEntry>,
    pub jobs: HashMap<&'static str, JobEntry>,
    pub cleanups: Vec<CleanupEntry>,
    pub message_hooks: Vec<HookEntry>,
    pub capabilities: Vec<String>,
    pub call_watches: Vec<WatchEntry>,
    pub meeting_watches: Vec<meetings::WatchEntry>,
    pub sealed: Vec<Sealed>,
}

fn index<T>(
    kind: &str,
    entries: impl Iterator<Item = (&'static str, T)>,
) -> HashMap<&'static str, T> {
    let mut map = HashMap::new();
    for (name, entry) in entries {
        assert!(
            map.insert(name, entry).is_none(),
            "two features define the {kind} {name}"
        );
    }
    map
}

impl Registry {
    /// Panics if two features claim one name. That is a mistake in the code,
    /// and every start and every test finds it.
    pub fn new(modules: &mut [Module], env: &Env) -> Self {
        let mut capabilities: Vec<String> = modules
            .iter()
            .flat_map(|m| m.capabilities.iter())
            .filter(|capability| (capability.ready)(env))
            .map(|capability| capability.name.to_owned())
            .collect();
        capabilities.sort();
        Self {
            commands: index(
                "command",
                modules.iter_mut().flat_map(|m| m.commands.drain(..)),
            ),
            queries: index(
                "query",
                modules.iter_mut().flat_map(|m| m.queries.drain(..)),
            ),
            streams: index(
                "stream",
                modules.iter_mut().flat_map(|m| m.streams.drain(..)),
            ),
            jobs: index("job", modules.iter_mut().flat_map(|m| m.jobs.drain(..))),
            cleanups: modules
                .iter_mut()
                .flat_map(|m| m.cleanups.drain(..))
                .collect(),
            message_hooks: modules
                .iter_mut()
                .flat_map(|m| m.message_hooks.drain(..))
                .collect(),
            capabilities,
            call_watches: modules
                .iter_mut()
                .flat_map(|m| m.call_watches.drain(..))
                .collect(),
            meeting_watches: modules
                .iter_mut()
                .flat_map(|m| m.meeting_watches.drain(..))
                .collect(),
            sealed: modules
                .iter_mut()
                .flat_map(|m| m.sealed.drain(..))
                .collect(),
        }
    }

    /// Splits `prefix:key` and finds the feature that serves it.
    pub fn stream<'a>(&self, name: &'a str) -> Result<(StreamEntry, &'a str)> {
        let (prefix, key) = name.split_once(':').unwrap_or((name, ""));
        let entry = self.streams.get(prefix).ok_or_else(Error::not_found)?;
        Ok((*entry, key))
    }
}
