# Identity-100 Linux diagnostic

The [run](diagnostic/runs.json) used release build
`2a2ec627e187bcf017bd879fbecff8424d7e98bd` on WSL2 and Docker Desktop.
This is a single local diagnostic. The three reference Linux + Host runs
for Checkpoint B are outstanding. See the [runbook](../../m0c/README.md)
for the tagged source, test-only Better Auth schema extension, local issuer,
storage and clock details.

**Checkpoint B dependency.** In 1.x, better-auth 1.6.33 writes lockout
fields absent from the @convex-dev/better-auth 0.12.5 schema. This affects
enrollment and every TOTP or backup-code verification. This diagnostic
relied on a disposable schema extension for `failedVerificationCount` and
`lockedUntil`. Checkpoint B needs a fixed 1.x bridge or explicit owner
acceptance of that limitation as well as the reference evidence.

The [canonical fixture](fixture.json) has SHA-256
`c60a3beea5c741bcc1f8c5dbade14d0f673893fd8c5629cd954d501726dd4394`.
The native Convex snapshot included 60 sessions. The logical export and
all accepted importer inputs matched SHA-256
`f874b002a65f9680dabc8314d4f7531f1fb055de07fb95dc7826611689ec0949`.
A changed email failed the digest check. Updating the manifest digest
as well failed at the durable checkpoint with `changed export`. Both
attempts left the cursor and identity count at 50. Resume started at 50.
A repeated resume wrote no rows.

| Comparison | Matches |
| --- | ---: |
| Local password checks | 60/60 |
| Ridgeline issuer and subject | 40/40 |
| Owner assignments | 2/2 |
| Ban rows including reason and expiry | 21/21 |
| Restored factors with both envelopes decrypted | 11/11 |
| Fixed-clock TOTP and preserved recovery | 10/10 |
| Body digests by key version | 50/50 and 50/50 |
| Upload digests by key version | 25/25 and 25/25 |
| Message-to-file links | 50/50 |
| Policy decisions | 200/200 |

The native record inventory and the restored Postgres rows produced the
same `recordArrays` digest. The 50 attachment links stayed on their source
messages. The other five message arrays had zero entries in this fixture.
Rehashed truncation tests exercise nonempty values for all six fields.

Each verified factor rejected the spent code, accepted an unused code once and
rejected reuse. Each of the five policy groups had 20 allows and 20
denials. Both evaluators used the same measured timestamps. There were
zero duplicate rows, rejected rows or target sessions.

The 60 password checks include a Unicode signup through the tagged API.
Of 100 identities, 77 had memberships and 23 did not. The snapshot
contained 24 audit events, 94 member-role links and 21 private channel
memberships. The manifest also counts 23 category overrides, 27 channel
overrides and two owner assignments. Ten permanent and ten one-hour bans
were active at export.
The owner issued two additional one-second bans. Both expired before
export. The source pruned 059’s row and retained 057’s. The importer
preserved 057’s row and both evaluators treated it as inactive.

The report marks 009’s legacy null verification flag as `source_legacy`.
Postgres recorded a verified factor. User 010 retained five failures and
the original lock deadline. The pending factor stayed inactive and kept
all ten backup codes. The other 89 identities had no factor.

The 20 successful downloads covered 19 public files and one private file.
Reader 021 had no explicit roles and relied on implicit `@everyone` to
view the private channel and download file 021. Reader 023 failed both
checks on the same channel because its ViewChannel denial applied even
after deletion of the parent category.

All four unbanned non-members failed the public download membership check.
They included 057, kicked user 058, 059 and invite-only signup 060.
An explicit SendMessages grant could not give 060 access either.
The other download denials covered 13 private non-readers, two ViewChannel
denials (023 and 043) and one active ban (081).

The fixture manually restored stale moderator and private memberships
for 081 after the ban. The v1.9.1 ban path cannot produce this synthetic
state. It isolates the download ban check. User 081 passed the role,
override and private checks and failed the ban and download checks.
