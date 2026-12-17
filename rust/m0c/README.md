# Identity-100 restore

Run from `rust/` on Linux with the pinned Rust and JavaScript toolchains, Python
3.12, Docker Compose v2, libfaketime, a full checkout including `v1.9.1` and
`bun install --frozen-lockfile` at the repository root. Set `FAKETIME_LIB` to
the absolute path of libfaketime.so.1 if installed outside /usr/lib.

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

This research importer accepts only the pinned Identity-100 layout. Use a
fresh isolated database. The harness generates its own secrets, selects the
tag by peeled commit and deploys the archived Convex project with a private
fixture module. The Git checkout and installed dependencies stay unchanged.

The tagged Better Auth plugin sends failedVerificationCount on enrollment,
which its component schema rejects. The harness adds typed optional
failedVerificationCount and lockedUntil fields to the **disposable**
component. The manifest identifies this extension. It leaves the validators,
rate limits, session checks and lockout logic active. Enrollment uses the
HTTP API with the signup cookie and spends one backup code before TOTP.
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
