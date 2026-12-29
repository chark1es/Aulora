# The 2.0 server

One process with Postgres. It serves commands, queries and live streams to every client.
The wire types are in [`aulora-api`](../crates/api/src/lib.rs).

Run it with

- `AULORA_SITE_URL`, the public address, and if needed `AULORA_LISTEN` (`127.0.0.1:38200`)
- `DATABASE_URL`, for a database role that owns nothing
- `AULORA_MIGRATION_DATABASE_URL`, for the role that owns the tables
- `AULORA_ENCRYPTION_KEY`, or a key manager as [the crypto crate](../crates/crypto/README.md#root-keys)
  describes.

It migrates the database, gives the serving role its rights, and then listens. Put TLS in front.
Without `AULORA_MIGRATION_DATABASE_URL`, a server with separate roles only checks that its migrations
have run. A [real deployment](../deploy/README.md) does it that way: `aulora setup-database` migrates,
and the server never learns the owner's password.
Except on localhost, it refuses to start if the serving role could change the tables, because then
nothing would protect [second factors](src/identity/README.md#second-factors) from it.

## Add a feature

1. Put its wire types in `crates/api/src/<feature>.rs`. Implement `Command` or `Query` on
   each request. A name is `feature.action`.
2. In `src/<feature>/`, implement [`Handle`](src/module.rs) for commands, `Answer` for
   queries, `Stream` for live feeds and `Job` for background work.
3. Export `pub fn module() -> Module` and add it to `modules()` in [lib.rs](src/lib.rs).
   Take migration versions from the feature's range in
   [the execution plan](../../docs/rust-redesign/execution.md#server-layout), and never
   change a merged migration.
4. Test it through [`tests/support`](tests/support/mod.rs), which starts a real server on
   a database of its own with a clock that you move. [`tests/base.rs`](tests/base.rs) is
   an example with every part.

## What you get, and what you must do

**Commands** run in one transaction and commit at most once for each user and operation ID.
A repeat with the same content gets the first answer, also under another epoch. The same ID
with other content is a conflict. A refused command leaves nothing behind.

- Check access inside the command, every time. Being signed in proves only who it is.
- Lock policy rows first, then your rows by table and key. Streams are locked on commit.
- A frame has at most 256 KB. Set `Command::LARGE` in `aulora-api` for a command that carries a whole
  document, so that clients know it too.
- Announce changes with `ctx.emit`. Event data is stored unencrypted, so put IDs in it and
  read the content in `Stream::hydrate`.
- After changing what someone may see, call `ctx.access_changed`. If the command takes
  access away, also set `REVOKES`.
- Count failed attempts before the transaction begins: name them in `GUESSES`, or use `limit::take` on a
  connection that you give back first. Inside a command, a
  refusal puts the token back.

**Streams** are ordered, without gaps, and authorized again before every batch. A client that
missed too much gets a fresh snapshot, so keep snapshots bounded and page the rest with a query.
A stream that a device follows for many keys, and that nobody looks at by itself, says so with `BESIDE`. It is opened
after the others, and answers for many keys at once in `allowed` and `snapshots`.

**One connection for each request.** A command, a query and a stream hold one of the server's 32 connections until
they are done. Never take a second one meanwhile, not even through another feature or the log of the files: enough
requests at once would all wait for each other, and nobody else would get an answer.

**Stopping.** Whatever a stopping program waits for has a limit in [`stopping.rs`](src/stopping.rs). Close a pool
with `stopping::close`: `PgPool::close` waits for every connection that is out, for ever if a variable still holds
one. So a test gives back what it took before it closes its server.

**Lanes.** Each job names a `LANE` with workers of its own. One that waits for another server, the storage or a model
never belongs to `Lane::Usual`. A periodic job is never given up: after its last try it waits for its next turn.

**Jobs** can run more than once. Write their effects in `run.begin()`, which only the job's
current holder can commit, or make them safe to repeat. After the last try a job stays in the
table as `dead`.

**Settings and requests.** Read variables with `state.env()` and call other servers with
`state.outbound()`, so that tests can replace both. Outbound requests follow no redirect.
Owners can change [some variables](src/administration/README.md) in the app. Read those with
`administration::environment`.

**Rate limits by address.** Extract `Address`. It believes `X-Forwarded-For` only from the
proxies in `AULORA_TRUSTED_PROXIES`, a list of addresses or CIDR ranges. Without that setting
everyone behind a proxy shares the proxy's limit. IPv6 counts by /64.

**Secrets.** Seal them with `state.keys()` under a `Context` that names what they belong to. Never
put a password, code or token into a command: its receipt keeps a copy of the output for 31 days.
Use a route instead. Take its JSON with `http::Body` and never with axum's `Json`, whose refusal quotes
what was sent. Never store a plain hash of something that a person could guess, such as text, a
short code or an address. `state.keys().fingerprint` makes one that needs the server's key.

**People.** Check `access` for what someone may do. For a sensitive change also call
`identity::confirmed`, which wants a password or second factor from the last ten minutes. Send
mail with `mail::enqueue` inside the transaction. If a letter can be void before it goes out, such as
one with a code, say what it is about with [`About`](src/mail/about.rs). The mail job asks right before
each try whether it still counts, and drops it if not.

**Notices.** To wake people's devices, call `notifications::notify` in the transaction of what
happened, see [its guide](src/notifications/README.md#send-a-notice).

**Addresses from people.** Mark a request with `Request::public` when a person chose its address, and
check the address with `outbound::public_url` when it is saved. It then can't reach the server's own
network. `Outbound::deliver` also says after a failure whether the request may have arrived.

**Sealed columns.** Name each one with `Module::sealed("table", "column", scope, record)`, where `record` is
SQL for the ID that the seal is bound to. After a change of the root key,
[`reseal.rs`](src/reseal.rs) seals it again. The table needs a primary key. A column with fingerprints is
`marked`, or `marked_for_now` if nothing compares them under an older key. The tests fail when they close
their server if something is sealed in a column without a name. So write a test that stores one.

**Append-only tables.** List them with `Module::append_only`, and the serving role can't change
their rows.

**Data from 1.x.** Implement `Import` for your parts of the old tables. [The import
guide](../../docs/rust-redesign/import.md#add-an-importer-for-a-feature) shows how, and lists what is missing.

**Endings.** Implement `Cleanup` for rows that belong to a session or a person, such as push
tokens. It runs when a session ends and when an account is deleted. `Cleanup::access` runs before
every commit that called `ctx.access_changed`. Use it for what stays open outside the database, such
as a seat in a call, or runs on in it, such as a timer. Streams and queries check access themselves
and don't need it.

**Optional features.** `Module::capability_if` announces a feature only on a server that has its
settings.

**Errors.** `Error::not_found` covers both missing and hidden. A failure's message is shown to
people, so never put internal detail or private text in it.

## Decisions

- **Late commits** (an open M2 decision). `Check` waits for a running copy of the operation. If
  nothing was committed, it leaves a fence, and no copy from an older epoch can commit after the
  client has read `Absent`.
- **Retry epochs** are the server's time when the connection opened. They accept new operations
  for 14 days. Receipts are kept for 31 days, so an operation never outlives its receipt.
- **Receipts recognize a command by a keyed digest** of its content, its ID and who sent it. A plain
  digest would let anyone with a copy of the database confirm a guess of a short message. The digest
  names its key version, so a retry is recognized after a rotation, a restart and on another server.
  If that key is gone, the retry is refused. So keep an old key for at least 31 days.
- **Revocation** (replaces the M0b delivery leases). A batch must be written within two seconds
  of the moment before its access check. A revoking command answers three seconds after its commit.
  Signing oneself out is the exception and [answers at once](src/identity/README.md#sessions).
  A socket keeps that answer beside its loop and goes on with everything else. So answers can
  overtake each other, and the changes that a command made can arrive before its answer.
  Nothing that was allowed before can still be written after the answer, and no write needs a row
  in the database. As in M0b, this assumes that no process is paused for longer than the
  one-second margin between a deadline check and its write.
  The answer to a query has no deadline. If it took more than two seconds, it counts only if nobody's access has
  changed meanwhile that concerns its reader. Otherwise the client asks again.
- **Wakes** use one Postgres `NOTIFY` for each changed stream in a transaction. They only say
  that something changed, so losing one delays delivery until the next 30-second check. The M2 and
  M5 [benchmark](../../docs/rust-redesign/architecture.md#backend-benchmark) compares this with
  coalescing and polling.
