# Identity-100 Linux diagnostic

The [diagnostic](diagnostic/runs.json) used release build
`04f370515346788db3fd4fca6e1e5f202136da70` on an Ubuntu 24.04 GitHub
Actions runner. The [CI job](https://github.com/chark1es/Aulora/actions/runs/51905883595/job/160479781092)
uploaded the verified diagnostic before detecting that the previous archive
was stale. The three reference Linux + Host runs for Checkpoint B remain
outstanding. See the [runbook](../../m0c/README.md) for the tagged source,
test-only Better Auth schema extension, local issuer, storage and clock
details. The source stack installed its dependencies from the `v1.9.1`
lockfile in a temporary directory.

**Checkpoint B dependency.** In 1.x, better-auth 1.6.33 writes lockout
fields absent from the @convex-dev/better-auth 0.12.5 schema. This affects
enrollment and every TOTP or backup-code verification. This diagnostic
relied on a disposable schema extension for `failedVerificationCount` and
`lockedUntil`. Checkpoint B needs a fixed 1.x bridge or explicit owner
acceptance of that limitation as well as the reference evidence. 1.x `main`
added both fields in [#147](https://github.com/chark1es/Aulora/pull/147);
`v1.9.1` still lacks them.

The [canonical fixture](fixture.json) has SHA-256
`91e8a3c6b016b6701ede5614461608fe5cf08aded479d0e78ab25d3c2c1a6fb4`.
The native Convex snapshot included 60 sessions. The logical export and
all accepted importer inputs matched SHA-256
`e03998416ff7975765e8cc044231a346a8801ae735a8b605ba14953327a81065`.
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
| Body digests by key version | 54/54 and 50/50 |
| Upload digests by key version | 25/25 and 25/25 |
| Message-to-file links | 50/50 |
| Policy decisions | 200/200 |

The native record inventory and the restored Postgres rows produced the
same `recordArrays` digest. The 50 attachment links stayed on their source
messages. The root has one reply participant. The other four arrays
had zero entries. The 104 bodies include a root, soft-deleted reply, thread
response and generated pin notice. The reply, thread and notice point to
the root. The edit, pin and deletion timestamps each match the snapshot.
The independent logical map and native inventory agree with all 50 file
links and six scalar fields. Resume ended at cursor 254.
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
