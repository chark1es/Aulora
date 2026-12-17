# Identity-100 Linux diagnostic

The [run](diagnostic/runs.json) used release build
`efce245b409a2b11e6bc9a66f788cf212dcbc31e` on WSL2 and Docker Desktop.
This is a single local diagnostic. The three reference Linux + Host runs
for Checkpoint B are outstanding. See the [runbook](../../m0c/README.md)
for the tagged source, test-only Better Auth schema extension, local issuer,
storage and clock details.

The [canonical fixture](fixture.json) has SHA-256
`06540f4c510b273fd001e9a68621471b40a268887c6914da86fc03509d02c842`.
The native Convex snapshot included 60 sessions. The logical export and
all accepted importer inputs matched SHA-256
`745f12e93f5bd010a1f31a7c7a613371c545f4c718a9e6a395d9026c3d618052`.
A changed input failed at the digest gate. Postgres held 50 identities
after interruption. Resume started at 50 and a repeated resume wrote no rows.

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
