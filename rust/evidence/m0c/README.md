# Identity-100 Linux diagnostic

The [run](diagnostic/runs.json) used release build
`5c673593305852430ba36d582f9ba3d8d5b71c9c` on WSL2 and Docker Desktop.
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
`3f43383aa75bbdc8b862b107657ae7f738105f00c8bcd55e45b7a1ea5d721ac3`.
The native Convex snapshot included 60 sessions. The logical export and
all accepted importer inputs matched SHA-256
`60e2408d5f1d8a5db726ac19e412dae03ebb65e36e31c35a981ef50ed0fef1b1`.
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
| Restored factors with both envelopes decrypted | 11/11 |
| Fixed-clock TOTP and preserved recovery | 10/10 |
| Body digests by key version | 50/50 and 50/50 |
| Upload digests by key version | 25/25 and 25/25 |
| Policy decisions | 200/200 |

Each verified factor rejected the spent code, accepted an unused code once and
rejected reuse. Each of the five policy groups had 20 allows and 20
denials. Both evaluators used the same measured timestamps. There were
zero duplicate rows, rejected rows or target sessions.

The 60 password checks include a Unicode signup through the tagged API.
Of 100 identities, 78 had memberships and 22 did not. A kick, a pruned
temporary ban and a signup without invite redemption account for the
three unbanned non-members. The 20 bans included ten permanent and ten
temporary bans. One banned account had stale membership grants. The
snapshot contained 23 audit events and 20 private readers.

The ten verified factors included one legacy null flag and one lockout
with five failures and its original deadline. The pending factor stayed
inactive and retained all ten backup codes. The other 89 identities had
no factor.

The banned member passed the role, override and private gates and failed
the ban and download checks. Download denials comprised 18 private
non-readers, one active ban and one public ViewChannel denial.
