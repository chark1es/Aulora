# Final 1.x export

This is the contract between the last 1.x release (the bridge) and the 2.0 importer.
Under decision D8 the importer accepts this export and nothing else. The
[cutover contract](architecture.md#cutover-contract) says why each step exists.

The code is [`bridge.ts`](../../packages/convex/convex/bridge.ts),
[`bridge.mjs`](../../infra/docker/backup/bridge.mjs),
[`final-export.mjs`](../../infra/docker/backup/final-export.mjs) and
[`snapshot.mjs`](../../infra/docker/backup/snapshot.mjs). Change this page with them.

## Operator procedure

Run every command from `infra/docker` through the backup image. It must be the same
release as the server.

```sh
bridge() { docker compose --profile backups run --rm --no-deps backup bridge "$@"; }

bridge status        # phase, backfills and scheduled jobs
bridge prepare       # finish every backfill, and say how long it takes. People can go on working
bridge drain         # stop new calls and announce the move; messages still work
bridge freeze        # end calls, let running work finish, then refuse every write
docker compose stop bot-runner transcriber livekit
bridge gate 2.0.0    # send 1.x clients to the update screen
bridge export        # write the export and print its manifest digest
bridge verify /backup/bridge/<time>   # check a copy
```

Keep `--no-deps`. Without it Compose starts `setup` again before each command, which would
redeploy onto the frozen server.

Skip `livekit` in the `stop` command if the streaming profile is off. Also put
`AULORA_MIN_CLIENT_VERSION=2.0.0` in `.env`, so that a later `setup` run keeps it. Don't
redeploy or run `setup` while the server is frozen: its migrations would be refused.

The export is in the `backup-data` volume under `/backup/bridge/<time>`. It holds private data
and password hashes, so keep it off shared storage. To copy it out, with `aulora` as the
Compose project name:

```sh
docker run --rm --entrypoint cp -v aulora_backup-data:/from:ro -v "$PWD/export:/to" \
  postgres:17-alpine -a "/from/bridge/<time>/." /to/
```

The runner takes over a `backup-data` volume that an older release made. With your own Compose
file, see [If a backup fails](../../apps/docs/content/backups.md#if-a-backup-fails).

**A 1.x server restored from `convex.zip` starts frozen,** because the snapshot contains the
freeze. Run `bridge unfreeze` on it before `setup` or any sign-in. The
[rehearsal](bridge-rehearsal.md) shows the whole path, and [the first real move](first-move.md) is a
checklist for a server that people use.

To go back before traffic has switched, run `bridge gate off`, `bridge unfreeze` and
`docker compose up -d`. Writes reopen and held jobs return with their original time. A job
whose time has passed runs at once.

`bridge export` refuses the export and deletes its directory if any check below fails.
It takes the same lock as a backup, so it waits for one that is running and never shares a
directory with another export.

Two settings, passed with `run -e`, relax one check each. Both leave a trace in the manifest:

| Setting | Effect |
| --- | --- |
| `BRIDGE_ACCEPT_MISSING=1` | Accept rows whose stored file is already lost. They are listed in `storage.missing`. |
| `BRIDGE_ALLOW_UNRELEASED=1` | Accept a locally built image. `source.released` is `false`, and the importer must refuse it outside rehearsals. |

## What the freeze stops

| Phase | Writes and jobs | Calls | Reads |
| --- | --- | --- | --- |
| `open` | yes | yes | yes |
| `draining` | yes, so queued sends can land | no new ones | yes |
| `frozen` | refused | none | yes |

The phase is one row in `bridgeFreeze`. Every mutation reads it in its own transaction, so
a write either commits before the freeze or is refused. Better Auth's writes work the same
way. Actions check it before they run, so no new push, email, summary or licence report
starts on a frozen server. An action the scheduler starts goes back to the scheduler instead. HTTP routes answer 503 with `Retry-After`, except discovery and
file downloads. Sign-in and account changes answer 503. Session checks and token refresh
continue so people can still read, and they use the owner's saved settings, such as the rate
limit.

- The Convex WebSocket stays open because it also carries reads. A frozen server refuses
  every write on it. Media and bot sockets end when their containers stop.
- A session check can still delete an expired session row or create a missing token signing
  key. Neither is imported.
- An upload address issued up to an hour before the freeze still accepts bytes. They have
  no `files` row and are counted in `storage.unreferenced`.
- Remaining jobs are moved to `bridgeHeldJobs` with sealed arguments. The importer rebuilds
  jobs from their own records, such as `scheduledCalls`, and ignores this table.

**A busy server.** Every message starts a job, so `bridge freeze` doesn't wait for a moment
without any:

1. It waits for the jobs that are due when it begins. Further steps of a deletion count too,
   so the export has the result. If other new steps still come after `BRIDGE_DRAIN_TIMEOUT`
   (900 seconds), it warns and holds them. New pushes and emails never count.
2. It pauses scheduled actions. New ones wait, and running ones finish. Writes still work.
3. It freezes the server, then holds every job that is left.

Each of these reads the list of jobs once, in which Convex keeps the finished ones for a week. That is one for each
message and more, and it is read in pages of 200 inside the engine: about a minute for 60,000 of them. People can
write during the first two. Whatever has to be looked at again is newer, so the rest takes seconds.

A waiting action moves to a new entry every minute. So step 3 holds the jobs of each page as soon as it has read it.

**No held job is lost by a rollback.** A mutation that the freeze refuses left nothing behind,
so it is held and runs again. Scheduled actions are waiting, not cut short, so no push or email
is sent twice. The licence check is the one exception. A cron repeats it every 30 minutes.
Some jobs have less to do after a long freeze: a push for a message older than a day is not
sent, and an emailed join code may have expired.

**Everything that can write or start work.** All of it enters through one of these:

| Way in | Where it is refused |
| --- | --- |
| Public and internal mutations | `assertNotFrozen` in [`lib/freeze.ts`](../../packages/convex/convex/lib/freeze.ts), added to each by [`lib/functions.ts`](../../packages/convex/convex/lib/functions.ts) |
| Public and internal actions | `assertActionAllowed` in `lib/functions.ts`, before the action runs. `jobAction` there makes scheduled ones wait |
| HTTP routes: bots, MCP, webhooks, transcription, native sign-in, setup | The guarded `httpAction` in `lib/functions.ts` |
| Better Auth routes | `createAuth` in [`auth.ts`](../../packages/convex/convex/auth.ts) turns away new requests, except the reads listed in `lib/freeze.ts` |
| Better Auth's writes, from any request | [`authWrites.ts`](../../packages/convex/convex/authWrites.ts), which replaces the component's own write functions and checks the freeze row in the same transaction |
| Crons and scheduled jobs | They call the functions above, so the same check refuses them |
| Component functions | Only this app's own functions and routes can call them. Better Auth is the only component and has no crons |

These stay open on purpose: the `bridge:` controls, `files:download`, `encryptionKeys:prime`,
discovery, the OpenID redirect and the four session reads. A session check can delete an expired
session and create a missing signing key, and nothing else.

[`freeze-coverage.test.ts`](../../packages/convex/test/freeze-coverage.test.ts) finds every
function, route, auth endpoint and cron at run time and calls the functions and routes on a
frozen server. A new one without the check fails it, and so does a second component.

**Requests already running.** A request can pass its first check just before the freeze. Each
database write it makes afterwards still checks the freeze row in its own transaction, so it is
refused and the person gets an error. This also holds for sign-ups, password changes and
account deletions. No waiting time is needed, because nothing depends on how long a request
may run.

What such a request can still do:

- Call another service, for example to send an email. `bridge freeze` lets scheduled actions
  finish first, so this only concerns requests that a client had just started, and crons.
- Store or remove the bytes of an upload that has no `files` row.
- Stop halfway. A sign-up can leave a user without a sign-in method, and a deletion can leave
  a member without a user. `bridge export` warns about both and counts them in the manifest.

The admin key, the dashboard and direct database access are not covered.

The error text contains “temporarily unavailable” on purpose. Released 1.x clients read
that as an outage and keep the message in their local queue, where it can be exported.

`server.publicConfig` gains `bridge.phase`. The field is additive.

## Files

| File | Use |
| --- | --- |
| `manifest.json` | The only entry point for the importer |
| `manifest.sha256` | `sha256sum` line for `manifest.json` |
| `convex.zip` | `convex export --include-file-storage`: the import source |
| `postgres.dump` | Recovery of the old stack only; never an import source |

The operator writes down the manifest digest that `export` prints and gives it to the
importer. That separate copy is what detects a manifest and archive changed together.

## Manifest, version 1

All digests are lowercase hexadecimal SHA-256. Times are Unix milliseconds.

| Field | Meaning |
| --- | --- |
| `format`, `formatVersion` | `"aulora-bridge-export"` and `1` |
| `createdAt` | When the export started |
| `source.version`, `source.revision` | Release and full Git commit of the 1.x server |
| `source.released` | `true` only for a published image of that exact version |
| `source.apiVersion` | Discovery contract, `1` |
| `source.engine`, `source.engineReported` | Pinned Convex image with digest, and what the running engine reports at `/version` |
| `source.dependencies` | Pinned `convex`, `better-auth` and `@convex-dev/better-auth` versions |
| `freeze.id`, `drainingAt`, `frozenAt` | The freeze the export belongs to |
| `migrations.applied` | Markers from `server.appliedMigrations` |
| `migrations.progress[]` | `key`, `processed` and `skippedReferences` for each paged backfill |
| `migrations.backfills` | Every required backfill, all `true` |
| `encryption.provider`, `kekId`, `activeKeyVersion` | Key manager settings, without key material |
| `encryption.registered[]` | `keyVersion`, `provider`, `kekId` and `status` for each known version |
| `encryption.used[]` | `keyVersion`, sealed `envelopes` in rows and sealed `files` |
| `encryption.requiredSecrets[]` | Names of the settings the importer needs. Transfer them separately |
| `identity.users`, `owners[]`, `twoFactor` | Accounts, owner IDs and authenticator enrolments |
| `identity.accounts` | Sign-in methods by provider ID, such as `credential` or `oidc` |
| `identity.orphanedAccounts` | Sign-in methods whose account no longer exists |
| `identity.usersWithoutSignIn`, `membersWithoutUser` | What an interrupted sign-up or deletion leaves. Bots are not counted |
| `identity.providers[]` | Public provider settings, including the OIDC issuer |
| `artifacts.snapshot`, `artifacts.postgres` | `file`, `bytes` and `sha256` |
| `tables.<name>` | `rows`, `bytes` and `sha256` |
| `storage` | `objects`, `bytes`, `sha256`, `unreferenced` and `missing[]` |
| `externalObjects[]` | Objects outside the snapshot. Always empty in version 1 |
| `objectStore` | `bucket`, `objects` and `bytes` of the uploads bucket, or `null`. For the operator's records |
| `jobs.held`, `jobs.refused` | Jobs by function name: held for a rollback, or refused and not held. `refused` is normally empty |

**Tables.** The name is the directory in `convex.zip`. Better Auth tables start with
`_components/betterAuth/`. `sha256` and `bytes` cover the uncompressed
`<name>/documents.jsonl` entry exactly as stored, and `rows` counts its non-empty lines. A
table that Convex never created has 0 rows, 0 bytes and the digest of empty input. Read
64-bit permission masks from the JSON text without converting them to floating point.

**Stored files.** `_storage/documents.jsonl` gives each object's `_id`, `size` and base64
`sha256`. Its sealed bytes are in `_storage/<_id>` with an optional extension.
`storage.sha256` covers one line for each object, sorted by ID: `<id> <sha256> <size>` and a
newline. Bytes are still sealed: open them with the `sealedStorageId` of the `files` row, as
described in the [feature audit](feature-audit.md#2-encryption-and-key-recovery).

Convex keeps uploads in S3 or MinIO under internal names. The snapshot already contains all
of them, and the exporter compares each one with its recorded size and digest.

## What the exporter checks

- The server is frozen, and the snapshot contains the same `bridgeFreeze` row. That proves
  the snapshot was taken during this freeze.
- It is one freeze, with the same `id` and `frozenAt`, when the export begins, after
  `postgres.dump`, after `convex.zip` and right before the manifest is written. So both files
  hold the same state, even if somebody unfreezes the server and freezes it again meanwhile.
- Every backfill has finished: member roles, attachment scopes, member count, instance
  counters, owner list, pending owner deletions, `setup` migrations and the active key.
- The backup image and the server are the same release, and the engine is known.
- Better Auth data is present and every owner has an account.
- No Better Auth row was created or changed after `frozenAt`. This is a second look, because
  `authWrites.ts` already refuses such a write. It can't see a deletion, or a change to a row
  that records no change time, such as `twoFactor`. Session and signing-key rows are left out,
  since a session check may still write them. A write that finished in the same instant as the
  freeze can also be reported. If so, unfreeze, drain and freeze again.
- Every key version used in a row or file is registered.
- Every stored file is present and intact, and every reference to one resolves.
- No job is still scheduled or running.

`threadParticipants` can be incomplete on a workspace older than that table, because the
repair is manual and repeating it can bring back read mentions. The importer rebuilds participation from
messages instead of trusting this table.

## What the importer must do

1. Ask for the manifest digest and compare it with `manifest.json` before parsing further.
2. Require `format`, `formatVersion`, `source.released`, and the exact `source.version` and
   `source.revision` of the final bridge. Refuse anything else before writing.
3. Check `artifacts.snapshot`, then each table's digest and row count while reading it.
   Refuse a table in the archive that the manifest doesn't list, and the reverse.
4. Require `migrations.backfills` to be all `true` and `externalObjects` to be empty.
5. Check that each `requiredSecrets` value opens at least one envelope of every version in
   `encryption.used` before importing.
6. Leave sessions, verification codes, rate limits, presence, typing, calls, bot run state
   and `bridgeHeldJobs` behind, and report the row counts it skipped.

The version number and commit of the final bridge don't exist yet. The importer pins them
at M10, when that release is published. Until then rehearsals use `source.released: false`.
