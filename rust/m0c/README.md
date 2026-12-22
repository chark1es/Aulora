# Identity-100 restore

Run from `rust/` on Linux with the pinned Rust, Bun and Node.js toolchains,
Python 3.12, Docker Compose v2, libfaketime and a full checkout including
`v1.9.1`. No install in the checkout is needed. Each run installs the tagged
dependencies itself, which needs access to the package registry. Set
`FAKETIME_LIB` to
the absolute path of `libfaketimeMT.so.1` if installed outside `/usr/lib`.
The MT build serializes access to the shared clock buffers across Convex worker
threads. Each reset atomically replaces the uncached timestamp file inside
the container and checks a fresh Convex mutation. A mismatch triggers one
logged retry. A second mismatch outside the two-millisecond tolerance stops
the run.

```sh
python3 -B m0c/fixture.py
python3 -B m0c/run.py
python3 -B m0c/run.py --verify
python3 -B -m unittest discover -s m0c
```

The first run command builds a locked release importer and records a fresh
diagnostic under `target/m0c/diagnostic`. The verify command reconciles the
committed archive with the fixture, counts, traces, policy cases and Git
inputs. Review the two files in the new diagnostic directory before copying
them to `evidence/m0c/diagnostic`. The archive deliberately omits the native
snapshot, logical payload and all recovery material. It cannot restore data.

For owner evidence set `M0C_HOST` to a resolvable Host name configured for
noninteractive SSH and Docker. Install libfaketime on both machines. Use the
[reference machines](../../docs/rust-redesign/architecture.md), verify SSD,
Mutter, a dedicated VM and wired LAN manually. Remove any Docker context
override. Run `python3 -B m0c/run.py --strict` on Linux. The client probes
Host, starts Compose there, forwards the three loopback ports over SSH and
runs the importer on Linux. Each of the three runs has fresh databases,
keys, clock reset and seed. Archive and verify with `--strict --verify`.
The local and CI diagnostic cannot qualify Checkpoint B.

## Scope and source compatibility

The harness checks the pinned Identity-100 fixture and exact table sizes.
The research importer checks the tagged export layout against its inventory
and derives the restore cursor from the account and record arrays. The
verification probes still use Identity-100. Before writing, the importer
checks counts for every exported collection, including credentials, owners,
factors, bans, memberships, role links, channel memberships, category and
channel overrides, messages, files and embedded storage objects. The native
inventory also describes source-only tables such as sessions and audit logs.
Those rows stay behind. Counts detect truncation against the original
inventory. They cannot authenticate a rewritten inventory.

The tagged messages include required `attachmentIds` and `mentionUserIds`
and optional `broadcastDirectUserIds`, `mentionChannelIds`,
`mentionCategoryIds` and `replyParticipantIds`. Files have no array fields.
The manifest counts each field and hashes a canonical map from logical
record IDs to kind, native ID and ordered arrays. An omitted optional field
differs from an empty list. The importer checks string IDs, resolves every
attachment against exported files and rejects unexpected arrays. It checks
the map before writing and reconstructs it from Postgres during verification.
Moving a file to a different message changes the digest even when counts
and decrypted bytes match.

The same inventory binds presence and exact values of `replyToId`,
`threadRootId`, `systemTargetId`, `editedAt`, `deletedAt` and `pinnedAt`.
Each reference must name another restored message. Times are nonnegative
integer milliseconds. The owner's JWT exercises the tagged public
`messages:send`, `edit`, `remove` and `pin` mutations. Four extra bodies
cover an edited and pinned root, a soft-deleted reply, a thread response
and the generated pin notice. The tagged reader decrypts all four,
including the empty notice. The last batch ends at cursor 254.

The archive contains the synthetic source IDs and structural fields in
`sourceRecords`, plus the logical links and times in `sourceLinks`.
Both come from the native ZIP. Independently, `seedMap` records IDs
returned at creation and `historyTimes` captures exact milliseconds from
the tagged reader before export. Verification reconstructs every array,
reference and lifecycle timestamp from those observations and the fixture,
including omitted versus empty mentions. The importer resolves mentions
against restored users, channels and categories. The tagged
`withReplyParticipant` remembers at most four distinct recent reply
authors. Each listed user must have authored a response to that root.
The edit, pin and deletion all run at the fixed fixture clock (zero
offset from noon UTC). Each observation must be within two milliseconds
of that clock and agree exactly with the export.

Both `seedMap` and `historyTimes` live inside the archive. Without an
external anchor we cannot authenticate an archive and seed observations
rewritten together within the fixture constraints. This is outside the
honest-operator model for M0c.

A real export still needs a reader for the actual source version and revision,
a mapping for the deployment’s identity provider and a transfer and
verification path for external objects. The importer requires the pinned
`v1.9.1` tag and revision, the Ridgeline test IdP and `externalObjects == 0`.
`snapshot.export` uses fixture references to identify accounts, records and
channel placement. A production exporter must discover those links from the
source data and replace the fixture-specific verification probes.

Use a fresh isolated database. The harness generates its own secrets, selects the
tag by peeled commit and deploys the archived Convex project with a private
fixture module. It installs from the tag's own manifests and `bun.lock` with
`--frozen-lockfile` and no lifecycle scripts, inside a temporary directory with
its own Bun cache. Later dependency changes in the checkout do not reach the
source stack. The Git checkout and its installed dependencies stay unchanged.

**Checkpoint B remains open.** In v1.9.1, better-auth 1.6.33 writes
`failedVerificationCount` and `lockedUntil` but the @convex-dev/better-auth
0.12.5 component schema lacks those fields. This breaks enrollment and
every TOTP or backup-code verification, including attempts against older
enrollments. This run relied on a disposable schema extension that adds
both optional typed fields. It preserves validation, session checks, rate
limits and lockouts. The manifest identifies the extension. 1.x `main` has
since added both fields
([#147](https://github.com/chark1es/Aulora/pull/147)), but `v1.9.1` still
lacks them and this harness does not use that patch. Checkpoint B
requires a fixed 1.x bridge or explicit owner acceptance of this limitation,
in addition to the reference runs.

The HTTP fixture completes ten enrollments with signup cookies and spends one
backup code per account before TOTP. An eleventh stops after enablement.
The fixture uses the typed component adapter to set a legacy null verification
flag on 009 and five failures with a five-minute lock on 010. Rust decrypts
both envelopes for all eleven rows and compares the fixed-clock code and
unused backup code. The pending row keeps all ten codes and stays inactive.
Recovery probes for the ten verified rows run in rolled-back transactions.
These are offline integrity checks and do not grant access during a lockout.

User 060 signs up with a Unicode password that changes under NFKC. Rust
normalizes it before scrypt.
Ridgeline signs short-lived synthetic ID tokens locally. An internal action
checks the issuer, audience, signature and claims and provisions profiles via
Better Auth's OAuth adapter. Browser discovery and redirects are outside this
identity restore test.

The Compose test uses the 1.x local-storage option. The CLI snapshot includes
Better Auth and all objects, checked against the storage table. No separate
external object store is configured. The native ZIP and a normalized JSON
payload have separate digests. The latter contains the identities, factors,
ban records, permissions, encrypted records and storage bytes. Sessions and
signing keys stay behind. Plaintext digests come from the tagged SSE readers.
After export, each permission mutation executes fresh. Attachment reads use
distinct file and user pairs. With libfaketime frozen at each requested
second Convex may advance logical transaction time by a millisecond. Both
timestamps are recorded and the Rust evaluator receives the measured time.

The importer extends the M0b database with [restore tables](../import/schema.sql).
Batches of ten commit rows and cursor together. The singleton binds the
database to one payload. A second resume exercises the completed checkpoint.
Verification uses separate ephemeral keys, checks password hashes, and
redeems backup codes in row-locked transactions that roll back after testing
single use. A password update cannot replace the factor row. The target
stores original envelopes, including file bytes, in Postgres for this slice.
There is no live login, password reset endpoint, S3 cutover or external
effect. The launch server and final 1.x bridge remain later work.

## Mapping and verification

- A verified factor stays active even if the account flag is false. As in
  Better Auth, an absent or null verification flag on an existing row
  means verified. The report’s `source_legacy` field describes this source
  flag. The restored `factorState` comes from Postgres.
  Explicit false preserves the sealed enrollment as pending
  and inactive. An enabled account with a pending or absent factor requires
  recovery. No factor and no enabled flag means disabled. Missing or null failure
  counts default to zero and missing lock deadlines to null. Existing
  counters and deadlines survive the restore.
- The owner's Better Auth JWT calls the public `members:ban` mutation.
  The archive contains 100 identities, 77 memberships and 24 audit events.
  The owner bans 057 and 059 for one second at 11:59:58 UTC. At noon
  the fixture prunes only 059’s row. It exports 057’s expired row intact
  and checks that both evaluators treat it as inactive. The owner kicks 058
  and switches to invite-only signup before 060 registers without redeeming
  an invite.
  All four non-members fail the public download membership check. An
  explicit channel grant to send messages also fails for 060.
  The importer keeps all 21 bans by document ID, including optional reasons
  and expiries. Any unexpired or permanent row makes the ban active.
  It compares each actor, timestamp, reason and expiry with the snapshot.
  Reported issue times allow the same two milliseconds of source clock
  drift as the oracle. The ten active temporary bans last one hour each.
- The oracle exercises a keyless Administrator role, competing role masks,
  member overrides and removed members. Both member and role overrides
  grant Administrator at category and channel scope. The private channel
  refers to a deleted category. Reader 021 has no explicit roles and
  relies on implicit `@everyone` for ViewChannel. Reader 023 has a channel
  denial that still applies without the parent. They get opposite results
  for both private access and download of file 021.
- After the real ban mutation removes 081, the fixture inserts stale
  moderator and private memberships. This synthetic state isolates the
  download ban gate. The v1.9.1 ban path cannot produce it. Tagged role,
  override and private checks allow 081. Both the ban check and
  `files:authorizeDownload` deny 081. The fixture checks all 20 download
  denials by reason, including 13 private non-readers, four non-members,
  the active ban and ViewChannel denials for 023 and 043.
- At cursor 50 the harness changes an email. The original manifest rejects
  the new digest. With a matching replacement manifest the database rejects
  the changed export. Both probes must leave 50 identities and cursor 50.
  Verification also compares the archived fixture byte for byte with the
  generator and checks clock sources and SHA-256 fields. The binary digest
  identifies the local build. An archive alone cannot reproduce that binary.

## M2 decisions

- Sign the seed observations and archive together or publish their hash
  independently at capture time so a verifier can detect a joint rewrite.

- Decide how to handle an enabled account with only a `verified: false`
  enrollment. Better Auth 1.6.33 can still complete 2FA using a backup
  code. M0c preserves the row and marks the account `recovery_required`.
- Decide which record takes precedence after a non-atomic disable leaves
  a verified row on an account with the enabled flag off. M0c treats the
  row as an active factor.
