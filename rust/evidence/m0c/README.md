# Identity-100 Linux diagnostic

The [run](diagnostic/runs.json) used release build
`fd9297d3b710053c3460e9a1a0f63fd0d2b8cdc8` on WSL2 and Docker Desktop.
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
`1bb07fd579066679179835d4f68d736ab6b85cde113f6606fe849e51cd79fc4c`.
The native Convex snapshot included 60 sessions. The logical export and
all accepted importer inputs matched SHA-256
`92b867964d432885943eb28cef9a9781845bfa14839f29180db43cc7905c6ed4`.
A changed email failed the digest check. Updating the manifest digest
as well failed at the durable checkpoint with `changed export`. Both
attempts left the cursor and identity count at 50. Resume started at 50.
A repeated resume wrote no rows.

| Comparison | Matches |
| --- | ---: |
| Local password checks | 60/60 |
| Ridgeline issuer and subject | 40/40 |
| Owner assignments | 2/2 |
| Bans including reason and expiry | 20/20 |
| Fixed-clock TOTP and preserved recovery | 10/10 |
| Body digests by key version | 50/50 and 50/50 |
| Upload digests by key version | 25/25 and 25/25 |
| Policy decisions | 200/200 |

Each factor rejected the spent code, accepted an unused code once and
rejected reuse. Each of the five policy groups had 20 allows and 20
denials. Both evaluators used the same measured timestamps. There were
zero duplicate rows, rejected rows or target sessions.

The 60 password checks include a Unicode signup through the tagged API.
The public owner ban mutation removed 20 memberships and the corresponding
private channel assignments, leaving 80 members and 20 private readers.
All 20 bans retained their original issue times, reasons and expiries.
The importer stores each ban by source document ID. Each of 20 attachment
actors could read the public file and was denied the private file.
